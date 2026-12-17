//! Initial native Rust library backend.
//!
//! Supports monomorphic, first-order function bindings. Unsupported checked
//! constructs are diagnosed rather than erased, evaluated, or dynamically boxed.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::path::PathBuf;

use crate::diagnostic::Diagnostic;
use crate::infer::Type;
use crate::lexer::Span;
use crate::project::{CheckedProject, ProjectError, SourceModule};
use crate::syntax::{Binding, Expr, ExprKind, Item};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Function {
    module: usize,
    binding: usize,
    arity: usize,
}

impl Function {
    fn path(&self) -> String {
        format!(
            "super::__arem_module_{}::__arem_binding_{}",
            self.module, self.binding
        )
    }
}

#[derive(Clone)]
enum Symbol {
    Function(Function),
    Local(String),
    Unsupported(UnsupportedDeclaration),
}

#[derive(Clone)]
struct UnsupportedDeclaration {
    module: PathBuf,
    span: Span,
}

const DECLARATION_LIMIT: &str =
    "type, trait, and foreign declaration emission currently requires --emit-rust-bin";

type Environment = BTreeMap<String, Symbol>;
type Exports = BTreeMap<String, Symbol>;

struct Definition<'a> {
    source: &'a SourceModule,
    binding: &'a Binding,
    ty: &'a Type,
    environment: Environment,
}

/// Emit one self-contained Rust library file from a fully checked project.
/// The entry module's final own function bindings form its public Rust API.
/// All public exports are roots; only their transitively called functions are
/// lowered. Checking still precedes reachability, and top-level values remain
/// unsupported rather than being discarded as if initialization were effect-free.
pub fn emit_rust(checked: &CheckedProject) -> Result<String, ProjectError> {
    emit_library(checked, false)
}

/// Emit a no_std crate for the same first-order subset. Live String code uses
/// alloc; scalar-only libraries do not introduce an allocation dependency.
pub fn emit_rust_no_std(checked: &CheckedProject) -> Result<String, ProjectError> {
    for path in &checked.project.order {
        let source = &checked.project.modules[path];
        if crate::stdlib::by_path(path).is_some_and(|module| module.name.first() == Some(&"Std")) {
            return Err(source.error(error(
                Span { start: 0, end: 0 },
                "Std modules are unavailable in --no-std mode",
            )));
        }
        for item in &source.syntax.items {
            let rust = match item {
                Item::Type(declaration) => declaration.rust.as_deref(),
                Item::Trait(declaration) => declaration.rust.as_deref(),
                Item::Foreign(declaration) => Some(declaration.rust.as_str()),
                _ => None,
            };
            if rust.is_some_and(|path| path.starts_with("std::")) {
                return Err(source.error(error(item.span(), "Rust std paths are unavailable in --no-std mode; use core/alloc or hosted emission")));
            }
        }
    }
    emit_library(checked, true)
}

fn emit_library(checked: &CheckedProject, no_std: bool) -> Result<String, ProjectError> {
    let mut exports_by_file: BTreeMap<PathBuf, Exports> = BTreeMap::new();
    let mut definitions = BTreeMap::new();
    // Collect resolved definition-site environments first. Using source names
    // after this pass would break shadowing and conflate distinct definitions.
    for (module_id, path) in checked.project.order.iter().enumerate() {
        let source = &checked.project.modules[path];
        let mut environment = Environment::new();
        let mut exports = Exports::new();
        let signatures: BTreeMap<_, _> = checked.modules[path]
            .bindings
            .iter()
            .map(|binding| (binding.span, binding))
            .collect();
        let collected = (|| -> Result<(), Diagnostic> {
            for (binding_id, item) in source.syntax.items.iter().enumerate() {
                match item {
                    Item::Unopen { span, .. } => {
                        for name in &checked.modules[path].import_values[span] {
                            environment.remove(name);
                        }
                    }
                    Item::Open {
                        path: import_path,
                        rust: false,
                        span,
                        ..
                    } => {
                        let dependency = &source.dependencies[import_path];
                        for (name, symbol) in &exports_by_file[dependency] {
                            if checked.modules[path].import_values[span].contains(name) {
                                environment.insert(name.clone(), symbol.clone());
                            }
                            environment.insert(
                                format!("{}.{name}", import_path.join(".")),
                                symbol.clone(),
                            );
                        }
                    }
                    Item::Open { span, .. } => {
                        return Err(error(*span, "Rust import emission is not implemented yet"));
                    }
                    Item::Type(_) | Item::Foreign(_) | Item::Trait(_) | Item::Impl(_)
                        if path == &checked.project.entry =>
                    {
                        return Err(error(item.span(), DECLARATION_LIMIT));
                    }
                    Item::Impl(implementation) if implementation.foreign => {
                        // Evidence must be validated by Rust even if unused. The
                        // library backend cannot currently emit those adapters.
                        return Err(error(
                            item.span(),
                            "foreign implementation evidence requires --emit-rust-bin even when unused; Rust validation cannot be silently discarded",
                        ));
                    }
                    Item::Type(declaration) => {
                        for constructor in &declaration.constructors {
                            let symbol = Symbol::Unsupported(UnsupportedDeclaration {
                                module: path.clone(),
                                span: declaration.span,
                            });
                            environment.insert(constructor.name.clone(), symbol.clone());
                            if declaration.public && !declaration.opaque {
                                exports.insert(constructor.name.clone(), symbol);
                            } else {
                                exports.remove(&constructor.name);
                            }
                        }
                    }
                    Item::Foreign(declaration) => {
                        let symbol = Symbol::Unsupported(UnsupportedDeclaration {
                            module: path.clone(),
                            span: declaration.span,
                        });
                        environment.insert(declaration.name.clone(), symbol.clone());
                        if declaration.public {
                            exports.insert(declaration.name.clone(), symbol);
                        } else {
                            exports.remove(&declaration.name);
                        }
                    }
                    Item::Trait(_) | Item::Impl(_) => (),
                    Item::Let(binding) => {
                        let signature = signatures[&binding.span];
                        if path == &checked.project.entry && binding.name == "main" {
                            return Err(error(
                                binding.span,
                                "IO entry points are not supported by the initial Rust library backend",
                            ));
                        }
                        if binding.parameters.is_empty() {
                            return Err(error(
                                binding.span,
                                "Rust emission currently requires top-level function bindings; top-level values are not supported yet",
                            ));
                        }
                        let function = Function {
                            module: module_id,
                            binding: binding_id,
                            arity: binding.parameters.len(),
                        };
                        if binding.recursive {
                            environment.insert(binding.name.clone(), Symbol::Function(function));
                        }
                        definitions.insert(
                            function,
                            Definition {
                                source,
                                binding,
                                ty: &signature.ty,
                                environment: environment.clone(),
                            },
                        );
                        environment.insert(binding.name.clone(), Symbol::Function(function));
                        if binding.public {
                            exports.insert(binding.name.clone(), Symbol::Function(function));
                        } else {
                            exports.remove(&binding.name);
                        }
                    }
                }
            }
            Ok(())
        })();
        collected.map_err(|diagnostic| source.error(diagnostic))?;
        exports_by_file.insert(path.clone(), exports);
    }

    let roots: BTreeMap<_, _> = exports_by_file[&checked.project.entry]
        .iter()
        .filter_map(|(name, symbol)| {
            if let Symbol::Function(function) = symbol {
                Some((name.clone(), *function))
            } else {
                None
            }
        })
        .collect();
    let mut public_exports = Vec::new();
    for (name, function) in &roots {
        let definition = &definitions[function];
        let rust_name = export_name(name, definition.binding.span)
            .map_err(|diagnostic| definition.source.error(diagnostic))?;
        public_exports.push((rust_name, *function));
    }
    let mut pending: BTreeSet<_> = roots.values().copied().collect();
    let mut compiled = BTreeMap::new();
    let mut uses_alloc = false;
    while let Some(function) = pending.pop_first() {
        if compiled.contains_key(&function) {
            continue;
        }
        let definition = &definitions[&function];
        let mut generator = Generator {
            next_local: 0,
            calls: BTreeSet::new(),
            expression_types: &checked.modules[&definition.source.path].expression_types,
            unsupported: None,
            no_std,
            uses_alloc: false,
        };
        let generated = generator.function(
            definition.binding,
            definition.ty,
            &function,
            &definition.environment,
        );
        if let Some(declaration) = &generator.unsupported {
            return Err(checked.project.modules[&declaration.module]
                .error(error(declaration.span, DECLARATION_LIMIT)));
        }
        let code = generated.map_err(|diagnostic| definition.source.error(diagnostic))?;
        uses_alloc |= generator.uses_alloc;
        compiled.insert(function, code);
        for callee in generator.calls {
            if !compiled.contains_key(&callee) {
                pending.insert(callee);
            }
        }
    }

    let mut output = "// Generated by aremc. Do not edit.\n\n".to_owned();
    if no_std {
        output.push_str("#![no_std]\n");
        if uses_alloc {
            output.push_str("extern crate alloc;\n");
        }
        output.push('\n');
    }
    let mut current_module = None;
    // Stable source order, not traversal order, makes output deterministic and
    // keeps one Rust module per live source module. Entire dead modules disappear.
    for (function, code) in compiled {
        if current_module != Some(function.module) {
            if current_module.is_some() {
                output.push_str("}\n\n");
            }
            writeln!(output, "#[allow(dead_code, unused_parens, unconditional_recursion)]\nmod __arem_module_{} {{", function.module).unwrap();
            current_module = Some(function.module);
        }
        output.push_str(&code);
    }
    if current_module.is_some() {
        output.push_str("}\n\n");
    }
    for (rust_name, function) in public_exports {
        writeln!(output, "#[allow(unused_imports)]\npub use self::__arem_module_{}::__arem_binding_{} as {rust_name};", function.module, function.binding).unwrap();
    }
    Ok(output)
}

fn error(span: Span, message: impl Into<String>) -> Diagnostic {
    Diagnostic {
        span,
        message: message.into(),
    }
}

fn export_name(name: &str, span: Span) -> Result<String, Diagnostic> {
    if matches!(name, "self" | "Self" | "super" | "crate" | "_")
        || !name
            .chars()
            .next()
            .is_some_and(|ch| ch.is_ascii_alphabetic() || ch == '_')
        || !name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
    {
        return Err(error(
            span,
            format!(
                "cannot export `{name}` as a Rust identifier; use a Rust-compatible function name"
            ),
        ));
    }
    // Raw identifiers work for both ordinary names and keywords such as loop.
    Ok(format!("r#{name}"))
}

fn native_type(ty: &Type, span: Span, no_std: bool) -> Result<String, Diagnostic> {
    match ty {
        Type::Variable(_) => Err(error(
            span,
            "polymorphic functions are not supported by the initial Rust backend; use concrete annotations",
        )),
        Type::Function(..) => Err(error(
            span,
            "higher-order function types are not supported by the initial Rust backend",
        )),
        Type::Named { name, arguments } if name == "@ref" => {
            Ok(format!("&{}", native_type(&arguments[0], span, no_std)?))
        }
        Type::Named { name, arguments } if no_std && name == "String" && arguments.is_empty() => Ok("::alloc::string::String".into()),
        Type::Named { name, arguments } if arguments.is_empty() => {
            crate::stdlib::builtin_type(name)
                .and_then(|ty| ty.native_rust)
                .map(str::to_owned)
                .ok_or_else(|| {
                    error(
                        span,
                        format!("type `{ty}` is not supported by the initial Rust backend; source-defined types require --emit-rust-bin"),
                    )
                })
        }
        _ => Err(error(
            span,
            format!("type `{ty}` is not supported by the initial Rust backend; source-defined types require --emit-rust-bin"),
        )),
    }
}

struct Generator<'a> {
    next_local: usize,
    calls: BTreeSet<Function>,
    expression_types: &'a BTreeMap<Span, Type>,
    unsupported: Option<UnsupportedDeclaration>,
    no_std: bool,
    uses_alloc: bool,
}

impl Generator<'_> {
    fn native_type(&mut self, ty: &Type, span: Span) -> Result<String, Diagnostic> {
        fn allocated(ty: &Type) -> bool {
            match ty {
                Type::Named { name, arguments } => {
                    name == "String" || arguments.iter().any(allocated)
                }
                Type::Function(a, b) => allocated(a) || allocated(b),
                Type::Variable(_) => false,
            }
        }
        self.uses_alloc |= allocated(ty);
        native_type(ty, span, self.no_std)
    }
    fn unsupported(&mut self, declaration: &UnsupportedDeclaration) -> Diagnostic {
        self.unsupported = Some(declaration.clone());
        error(declaration.span, DECLARATION_LIMIT)
    }
    fn local(&mut self) -> String {
        let name = format!("__arem_local_{}", self.next_local);
        self.next_local += 1;
        name
    }

    fn function(
        &mut self,
        binding: &Binding,
        ty: &Type,
        function: &Function,
        environment: &Environment,
    ) -> Result<String, Diagnostic> {
        let mut result_type = ty;
        let mut parameters = Vec::new();
        let mut local = environment.clone();
        for parameter in &binding.parameters {
            let Type::Function(argument, result) = result_type else {
                return Err(error(
                    binding.span,
                    "expected an inferred function signature",
                ));
            };
            let rust_type = self.native_type(argument, parameter.span)?;
            let name = self.local();
            parameters.push(format!("{name}: {rust_type}"));
            if parameter.name != "_" {
                local.insert(parameter.name.clone(), Symbol::Local(name));
            }
            result_type = result;
        }
        let result_type = self.native_type(result_type, binding.span)?;
        let body = self.expression(&binding.value, &local)?;
        Ok(format!(
            "    pub fn __arem_binding_{}({}) -> {result_type} {{\n        {body}\n    }}\n",
            function.binding,
            parameters.join(", ")
        ))
    }

    fn expression(
        &mut self,
        expression: &Expr,
        environment: &Environment,
    ) -> Result<String, Diagnostic> {
        let span = expression.span;
        match &expression.kind {
            ExprKind::Number(value) => {
                let Type::Named { name, .. } = &self.expression_types[&span] else {
                    unreachable!("concrete numeric literal")
                };
                value
                    .rust_literal(crate::numeric::NumericType::from_name(name).unwrap())
                    .map_err(|message| error(span, message))
            }
            ExprKind::Boolean(value) => Ok(value.to_string()),
            ExprKind::String(value) => {
                self.uses_alloc = true;
                Ok(format!(
                    "::{}::string::String::from({value:?})",
                    if self.no_std { "alloc" } else { "std" }
                ))
            }
            ExprKind::Character(value) => Ok(format!("{value:?}")),
            ExprKind::Unit => Ok("()".into()),
            ExprKind::Name(path) => match environment.get(&path.join(".")) {
                Some(Symbol::Local(name)) => Ok(name.clone()),
                Some(Symbol::Function(_)) => Err(error(
                    span,
                    "first-class function values and partial applications are not supported by the initial Rust backend",
                )),
                Some(Symbol::Unsupported(declaration)) => Err(self.unsupported(declaration)),
                None => Err(error(
                    span,
                    format!(
                        "cannot lower trait or imported value `{}`; use --emit-rust-bin",
                        path.join(".")
                    ),
                )),
            },
            ExprKind::Apply { .. } => self.application(expression, environment),
            ExprKind::Field { .. }
                if expression
                    .value_path()
                    .is_some_and(|path| environment.contains_key(&path.join("."))) =>
            {
                self.expression(
                    &Expr {
                        kind: ExprKind::Name(expression.value_path().unwrap()),
                        span: expression.span,
                    },
                    environment,
                )
            }
            ExprKind::Record { .. }
            | ExprKind::Field { .. }
            | ExprKind::LetBind { .. }
            | ExprKind::Match { .. } => Err(error(
                expression.span,
                "records, let* bind sugar, and matching require the executable backend (--emit-rust-bin)",
            )),
            ExprKind::Function { .. } => Err(error(
                span,
                "anonymous functions are not supported by the initial Rust backend",
            )),
            ExprKind::Let { binding, body } => {
                if binding.recursive || !binding.parameters.is_empty() {
                    return Err(error(
                        binding.span,
                        "local function bindings are not supported by the initial Rust backend",
                    ));
                }
                // Resolve the RHS before installing the new name, preserving shadowing.
                let value = self.expression(&binding.value, environment)?;
                let name = self.local();
                let mut local = environment.clone();
                local.insert(binding.name.clone(), Symbol::Local(name.clone()));
                let body = self.expression(body, &local)?;
                Ok(format!("{{ let {name} = {value}; {body} }}"))
            }
            ExprKind::If {
                condition,
                then_branch,
                else_branch,
            } => {
                let condition = self.expression(condition, environment)?;
                let then_branch = self.expression(then_branch, environment)?;
                let else_branch = self.expression(else_branch, environment)?;
                Ok(format!(
                    "(if {condition} {{ {then_branch} }} else {{ {else_branch} }})"
                ))
            }
            ExprKind::Unary { operator, operand } => {
                let operand = self.expression(operand, environment)?;
                match operator.as_str() {
                    "&" => Ok(format!("&({operand})")),
                    "*" => Ok(format!("*({operand})")),
                    "+" => Ok(format!("({operand})")),
                    "-" => Ok(crate::numeric::rust_negation(&operand)),
                    _ => Err(error(
                        span,
                        format!("unsupported unary operator `{operator}`"),
                    )),
                }
            }
            ExprKind::Binary {
                operator,
                left,
                right,
            } => {
                let left = self.expression(left, environment)?;
                let right = self.expression(right, environment)?;
                if let Some(expression) = crate::numeric::rust_arithmetic(operator, &left, &right) {
                    return Ok(expression);
                }
                let operator = match operator.as_str() {
                    "=" => "==",
                    "<>" => "!=",
                    "<" => "<",
                    ">" => ">",
                    "<=" => "<=",
                    ">=" => ">=",
                    "&&" => "&&",
                    "||" => "||",
                    _ => {
                        return Err(error(
                            span,
                            format!("unsupported binary operator `{operator}`"),
                        ));
                    }
                };
                Ok(format!("({left} {operator} {right})"))
            }
            ExprKind::Annotated { expression, .. } => self.expression(expression, environment),
        }
    }

    fn application(
        &mut self,
        expression: &Expr,
        environment: &Environment,
    ) -> Result<String, Diagnostic> {
        let mut arguments = Vec::new();
        let mut callee = expression;
        loop {
            match &callee.kind {
                ExprKind::Apply { function, argument } => {
                    arguments.push(argument.as_ref());
                    callee = function;
                }
                ExprKind::Annotated { expression, .. } => callee = expression,
                _ => break,
            }
        }
        let Some(path) = callee.value_path() else {
            return Err(error(
                callee.span,
                "only named, fully applied function calls are supported by the initial Rust backend",
            ));
        };
        let function = match environment.get(&path.join(".")) {
            Some(Symbol::Function(function)) => function,
            Some(Symbol::Unsupported(declaration)) => return Err(self.unsupported(declaration)),
            Some(Symbol::Local(_)) => {
                return Err(error(
                    callee.span,
                    "higher-order calls are not supported by the initial Rust backend",
                ));
            }
            None => {
                return Err(error(
                    callee.span,
                    "trait method calls require the executable backend (--emit-rust-bin)",
                ));
            }
        };
        if arguments.len() != function.arity {
            return Err(error(
                expression.span,
                "partial or over-applied function calls are not supported by the initial Rust backend",
            ));
        }
        self.calls.insert(*function);
        let arguments = arguments
            .into_iter()
            .rev()
            .map(|argument| self.expression(argument, environment))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(format!("{}({})", function.path(), arguments.join(", ")))
    }
}
