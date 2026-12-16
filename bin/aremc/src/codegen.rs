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
}

type Environment = BTreeMap<String, Symbol>;
type Exports = BTreeMap<String, Function>;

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
    let mut exports_by_file: BTreeMap<PathBuf, Exports> = BTreeMap::new();
    let mut definitions = BTreeMap::new();
    // Collect resolved definition-site environments first. Using source names
    // after this pass would break shadowing and conflate distinct definitions.
    for (module_id, path) in checked.project.order.iter().enumerate() {
        let source = &checked.project.modules[path];
        let mut environment = Environment::new();
        let mut exports = Exports::new();
        let mut signatures = checked.modules[path].bindings.iter();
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
                        for (name, function) in &exports_by_file[dependency] {
                            if checked.modules[path].import_values[span].contains(name) {
                                environment.insert(name.clone(), Symbol::Function(*function));
                            }
                            environment.insert(
                                format!("{}.{name}", import_path.join(".")),
                                Symbol::Function(*function),
                            );
                        }
                    }
                    Item::Open { span, .. } => {
                        return Err(error(*span, "Rust import emission is not implemented yet"));
                    }
                    Item::Type(_) | Item::Foreign(_) | Item::Trait(_) | Item::Impl(_) => {
                        return Err(error(
                            item.span(),
                            "type, trait, and foreign declaration emission currently requires --emit-rust-bin",
                        ));
                    }
                    Item::Let(binding) => {
                        let signature = signatures
                            .next()
                            .expect("checked binding for each source binding");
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
                            exports.insert(binding.name.clone(), function);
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

    let roots = &exports_by_file[&checked.project.entry];
    let mut public_exports = Vec::new();
    for (name, function) in roots {
        let definition = &definitions[function];
        let rust_name = export_name(name, definition.binding.span)
            .map_err(|diagnostic| definition.source.error(diagnostic))?;
        public_exports.push((rust_name, *function));
    }
    let mut pending: BTreeSet<_> = roots.values().copied().collect();
    let mut compiled = BTreeMap::new();
    while let Some(function) = pending.pop_first() {
        if compiled.contains_key(&function) {
            continue;
        }
        let definition = &definitions[&function];
        let mut generator = Generator {
            next_local: 0,
            calls: BTreeSet::new(),
            expression_types: &checked.modules[&definition.source.path].expression_types,
        };
        let code = generator
            .function(
                definition.binding,
                definition.ty,
                &function,
                &definition.environment,
            )
            .map_err(|diagnostic| definition.source.error(diagnostic))?;
        compiled.insert(function, code);
        for callee in generator.calls {
            if !compiled.contains_key(&callee) {
                pending.insert(callee);
            }
        }
    }

    let mut output = "// Generated by aremc. Do not edit.\n\n".to_owned();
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

fn native_type(ty: &Type, span: Span) -> Result<&'static str, Diagnostic> {
    match ty {
        Type::Variable(_) => Err(error(
            span,
            "polymorphic functions are not supported by the initial Rust backend; use concrete annotations",
        )),
        Type::Function(..) => Err(error(
            span,
            "higher-order function types are not supported by the initial Rust backend",
        )),
        Type::Named { name, arguments } if arguments.is_empty() => {
            crate::stdlib::builtin_type(name)
                .and_then(|ty| ty.native_rust)
                .ok_or_else(|| {
                    error(
                        span,
                        format!("type `{ty}` is not supported by the initial Rust backend"),
                    )
                })
        }
        _ => Err(error(
            span,
            format!("type `{ty}` is not supported by the initial Rust backend"),
        )),
    }
}

struct Generator<'a> {
    next_local: usize,
    calls: BTreeSet<Function>,
    expression_types: &'a BTreeMap<Span, Type>,
}

impl Generator<'_> {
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
            let rust_type = native_type(argument, parameter.span)?;
            let name = self.local();
            parameters.push(format!("{name}: {rust_type}"));
            if parameter.name != "_" {
                local.insert(parameter.name.clone(), Symbol::Local(name));
            }
            result_type = result;
        }
        let result_type = native_type(result_type, binding.span)?;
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
            ExprKind::String(value) => Ok(format!("::std::string::String::from({value:?})")),
            ExprKind::Character(value) => Ok(format!("{value:?}")),
            ExprKind::Unit => Ok("()".into()),
            ExprKind::Name(path) => match environment.get(&path.join(".")) {
                Some(Symbol::Local(name)) => Ok(format!("{name}.clone()")),
                Some(Symbol::Function(_)) => Err(error(
                    span,
                    "first-class function values and partial applications are not supported by the initial Rust backend",
                )),
                None => Err(error(
                    span,
                    format!("cannot lower value `{}`", path.join(".")),
                )),
            },
            ExprKind::Apply { .. } => self.application(expression, environment),
            ExprKind::LetBind { .. } | ExprKind::Match { .. } => Err(error(
                expression.span,
                "let* bind sugar and matching require the executable backend (--emit-rust-bin)",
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
                let float = matches!(&self.expression_types[&operand.span], Type::Named { name, .. } if crate::numeric::NumericType::from_name(name).is_some_and(crate::numeric::NumericType::float));
                let operand = self.expression(operand, environment)?;
                match operator.as_str() {
                    "+" => Ok(format!("({operand})")),
                    "-" if float => Ok(format!("-({operand})")),
                    "-" => Ok(format!(
                        "({operand}).checked_neg().expect(\"Arem integer negation overflow\")"
                    )),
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
                let float = matches!(&self.expression_types[&left.span], Type::Named { name, .. } if crate::numeric::NumericType::from_name(name).is_some_and(crate::numeric::NumericType::float));
                let left = self.expression(left, environment)?;
                let right = self.expression(right, environment)?;
                let checked = match operator.as_str() {
                    "+" => Some(("checked_add", "addition overflow")),
                    "-" => Some(("checked_sub", "subtraction overflow")),
                    "*" => Some(("checked_mul", "multiplication overflow")),
                    "/" => Some(("checked_div", "division by zero or overflow")),
                    _ => None,
                };
                if let Some((method, failure)) = checked.filter(|_| !float) {
                    return Ok(format!(
                        "({left}).{method}({right}).expect(\"Arem integer {failure}\")"
                    ));
                }
                let operator = match operator.as_str() {
                    "+" | "-" | "*" | "/" if float => operator.as_str(),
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
        let ExprKind::Name(path) = &callee.kind else {
            return Err(error(
                callee.span,
                "only named, fully applied function calls are supported by the initial Rust backend",
            ));
        };
        let Some(Symbol::Function(function)) = environment.get(&path.join(".")) else {
            return Err(error(
                callee.span,
                "higher-order calls are not supported by the initial Rust backend",
            ));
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
