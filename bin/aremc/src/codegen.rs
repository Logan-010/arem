//! Native Rust library backend with first-order data and generic callback parameters.
//!
//! Supports constrained generic functions, static traits, nominal data, and matching. Unsupported checked
//! constructs are diagnosed rather than erased, evaluated, or dynamically boxed.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::path::PathBuf;

use crate::diagnostic::Diagnostic;
use crate::infer::Type;
use crate::lexer::Span;
use crate::project::{CheckedProject, ProjectError, SourceModule};
use crate::syntax::{Binding, Expr, ExprKind, Item};

mod callables;
mod patterns;
mod records;
mod traits;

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
    Constructor { nominal: String, variant: usize },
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
    predicates: &'a [crate::infer::Predicate],
    environment: Environment,
}

/// Emit one self-contained Rust library file from a fully checked project.
/// The entry module's own public types and final function bindings form its Rust API.
/// All public exports are roots; only their transitively called functions are
/// lowered. Checking still precedes reachability, and top-level values remain
/// unsupported rather than being discarded as if initialization were effect-free.
pub fn emit_rust(checked: &CheckedProject) -> Result<String, ProjectError> {
    emit_library(checked, false)
}

/// Emit a no_std crate for the same first-order subset. Live String layouts and
/// recursive edges use alloc; scalar-only libraries do not require allocation.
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
    let records = records::catalog(checked);
    let mut used_records = BTreeSet::new();
    let mut public_records = Vec::new();
    let mut public_foreign_types = Vec::new();
    let mut public_traits = Vec::new();
    let mut method_functions = BTreeMap::new();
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
                    Item::Type(declaration) if declaration.rust.is_none() => {
                        if path == &checked.project.entry && declaration.public {
                            let nominal = &checked.modules[path].type_names[&declaration.span];
                            used_records.insert(nominal.clone());
                            public_records.push((
                                export_name(&declaration.name, declaration.span)?,
                                nominal.clone(),
                            ));
                        }
                        let nominal = &checked.modules[path].type_names[&declaration.span];
                        for (variant, constructor) in declaration.constructors.iter().enumerate() {
                            let symbol = Symbol::Constructor {
                                nominal: nominal.clone(),
                                variant,
                            };
                            environment.insert(constructor.name.clone(), symbol.clone());
                            if declaration.public && !declaration.opaque {
                                exports.insert(constructor.name.clone(), symbol);
                            } else {
                                exports.remove(&constructor.name);
                            }
                        }
                    }
                    Item::Trait(declaration) => {
                        if path == &checked.project.entry && declaration.public {
                            public_traits.push((
                                export_name(&declaration.name, declaration.span)?,
                                checked.modules[path].trait_exports[&declaration.name].clone(),
                            ));
                        }
                    }
                    Item::Impl(implementation) if implementation.foreign => (),
                    Item::Impl(implementation) => {
                        for method in &implementation.methods {
                            let function = Function {
                                module: module_id,
                                binding: source.syntax.items.len() + method.span.start,
                                arity: function_arity(method),
                            };
                            method_functions.insert(
                                crate::infer::MethodRef {
                                    module: path.clone(),
                                    span: method.span,
                                },
                                function,
                            );
                            let mut method_environment = environment.clone();
                            if method.recursive {
                                method_environment
                                    .insert(method.name.clone(), Symbol::Function(function));
                            }
                            definitions.insert(
                                function,
                                Definition {
                                    source,
                                    binding: method,
                                    ty: &checked.modules[path].binding_types[&method.span],
                                    predicates: &[],
                                    environment: method_environment,
                                },
                            );
                        }
                    }
                    Item::Type(declaration) if declaration.rust.is_some() => {
                        if path == &checked.project.entry && declaration.public {
                            public_foreign_types.push((
                                export_name(&declaration.name, declaration.span)?,
                                declaration.rust.clone().unwrap(),
                            ));
                        }
                    }
                    Item::Type(_) | Item::Foreign(_) if path == &checked.project.entry => {
                        return Err(error(item.span(), DECLARATION_LIMIT));
                    }
                    Item::Type(_) => unreachable!("all type declarations handled above"),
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
                            arity: function_arity(binding),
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
                                predicates: &signature.predicates,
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
    let mut pending_traits: BTreeSet<_> = public_traits
        .iter()
        .filter(|(_, name)| checked.entry().traits[name].rust.is_none())
        .map(|(_, name)| name.clone())
        .collect();
    let mut compiled_traits = BTreeMap::new();
    let mut compiled = BTreeMap::new();
    let mut uses_alloc = false;
    let mut uses_callable_contracts = false;
    uses_alloc |= public_foreign_types
        .iter()
        .any(|(_, path)| path.starts_with("alloc::"));
    while !pending.is_empty() || !pending_traits.is_empty() {
        if let Some(name) = pending_traits.pop_first() {
            if compiled_traits.contains_key(&name) {
                continue;
            }
            let (code, allocated, used, methods) =
                traits::native_trait(checked, &records, &name, &method_functions, no_std)?;
            uses_alloc |= allocated;
            used_records.extend(used);
            pending.extend(methods);
            compiled_traits.insert(name, code);
            continue;
        }
        let function = pending.pop_first().unwrap();
        if compiled.contains_key(&function) {
            continue;
        }
        let definition = &definitions[&function];
        let mut generator = Generator {
            checked,
            module: &checked.modules[&definition.source.path],
            method_functions: &method_functions,
            used_traits: BTreeSet::new(),
            next_local: 0,
            calls: BTreeSet::new(),
            expression_types: &checked.modules[&definition.source.path].expression_types,
            unsupported: None,
            no_std,
            uses_alloc: false,
            uses_callable_contracts: false,
            records: &records,
            used_records: BTreeSet::new(),
            checked_patterns: &checked.modules[&definition.source.path].checked_patterns,
            variables: BTreeMap::new(),
            callables: Vec::new(),
        };
        let generated = generator.function(
            definition.binding,
            definition.ty,
            &function,
            &definition.environment,
            definition.predicates,
        );
        if let Some(declaration) = &generator.unsupported {
            return Err(checked.project.modules[&declaration.module]
                .error(error(declaration.span, DECLARATION_LIMIT)));
        }
        let code = generated.map_err(|diagnostic| definition.source.error(diagnostic))?;
        uses_alloc |= generator.uses_alloc;
        uses_callable_contracts |= generator.uses_callable_contracts;
        used_records.extend(generator.used_records);
        pending_traits.extend(generator.used_traits);
        compiled.insert(function, code);
        for callee in generator.calls {
            if !compiled.contains_key(&callee) {
                pending.insert(callee);
            }
        }
    }

    let (bridge_code, bridge_alloc, bridge_records) =
        traits::evidence(checked, &records, &method_functions, no_std)?;
    uses_alloc |= bridge_alloc;
    used_records.extend(bridge_records);
    let (record_code, record_alloc) = records::emit(checked, &records, used_records, no_std)?;
    uses_alloc |= record_alloc;
    let mut output = "// Generated by aremc. Do not edit.\n\n".to_owned();
    if no_std {
        output.push_str("#![no_std]\n");
        output.push('\n');
    }
    if uses_alloc {
        output.push_str("extern crate alloc;\n");
    }
    let mut current_module = None;
    output.push_str(&record_code);
    if uses_callable_contracts {
        output.push_str("#[allow(dead_code)]\nmod __arem_callable_contracts {\n    pub(crate) fn reusable<A, B, F: Fn(A) -> B>(value: F) -> F { value }\n    pub(crate) fn consuming<A, B, F: FnOnce(A) -> B>(value: F) -> F { value }\n}\n\n");
    }
    output.push_str(&bridge_code);
    output.push_str("#[allow(dead_code, non_camel_case_types)]\nmod __arem_traits {\n");
    for code in compiled_traits.values() {
        output.push_str(code);
    }
    output.push_str("}\n\n");
    // Stable source order, not traversal order, makes output deterministic and
    // keeps one Rust module per live source module. Entire dead modules disappear.
    for (function, code) in compiled {
        if current_module != Some(function.module) {
            if current_module.is_some() {
                output.push_str("}\n\n");
            }
            writeln!(output, "#[allow(dead_code, unused_parens, unused_braces, unconditional_recursion)]\nmod __arem_module_{} {{", function.module).unwrap();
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
    for (rust_name, nominal) in public_records {
        writeln!(output, "#[allow(unused_imports)]\npub use self::__arem_records::__arem_record_{} as {rust_name};", records[&nominal].index).unwrap();
    }
    for (rust_name, path) in public_foreign_types {
        writeln!(output, "pub type {rust_name} = ::{path};").unwrap();
    }
    for (rust_name, name) in public_traits {
        if let Some(path) = &checked.entry().traits[&name].rust {
            writeln!(output, "pub use ::{path} as {rust_name};").unwrap();
        } else {
            writeln!(
                output,
                "pub use self::__arem_traits::{} as {rust_name};",
                traits::trait_identifier(checked, &name)
            )
            .unwrap();
        }
    }
    Ok(output)
}

fn error(span: Span, message: impl Into<String>) -> Diagnostic {
    Diagnostic {
        span,
        message: message.into(),
    }
}

fn type_variables(ty: &Type, variables: &mut BTreeSet<u32>) {
    match ty {
        Type::Variable(id) => {
            variables.insert(*id);
        }
        Type::Named { arguments, .. } => {
            for ty in arguments {
                type_variables(ty, variables);
            }
        }
        Type::Function(a, b) => {
            type_variables(a, variables);
            type_variables(b, variables);
        }
    }
}

/// Only contiguous function literals can be uncurried without replaying a strict
/// initializer prefix. Their closure kinds are still validated in generated Rust.
fn function_arity(binding: &Binding) -> usize {
    let mut arity = binding.parameters.len();
    let mut body = binding.value.as_ref();
    while let ExprKind::Function {
        parameters,
        body: following,
        ..
    } = &body.kind
    {
        arity += parameters.len();
        body = following;
    }
    arity
}

fn generic_arguments(arguments: &[String]) -> String {
    if arguments.is_empty() {
        String::new()
    } else {
        format!("<{}>", arguments.join(", "))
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

struct Generator<'a> {
    checked: &'a CheckedProject,
    module: &'a crate::infer::CheckedModule,
    method_functions: &'a BTreeMap<crate::infer::MethodRef, Function>,
    used_traits: BTreeSet<String>,
    next_local: usize,
    calls: BTreeSet<Function>,
    expression_types: &'a BTreeMap<Span, Type>,
    unsupported: Option<UnsupportedDeclaration>,
    no_std: bool,
    uses_alloc: bool,
    uses_callable_contracts: bool,
    records: &'a BTreeMap<String, records::Record<'a>>,
    used_records: BTreeSet<String>,
    checked_patterns: &'a BTreeMap<Span, crate::infer::CheckedPattern>,
    variables: BTreeMap<u32, String>,
    callables: Vec<(String, String)>,
}

impl Generator<'_> {
    fn allocation_crate(&self) -> &'static str {
        if self.no_std { "alloc" } else { "std" }
    }
    fn native_type(&mut self, ty: &Type, span: Span) -> Result<String, Diagnostic> {
        match ty {
            Type::Named { name, arguments }
                if name.starts_with("@rust:") && arguments.is_empty() =>
            {
                Ok(name[6..].into())
            }
            Type::Named { name, arguments }
                if arguments.is_empty()
                    && self
                        .checked
                        .entry()
                        .types
                        .get(name)
                        .is_some_and(|ty| ty.rust.is_some()) =>
            {
                let path = self.checked.entry().types[name].rust.as_ref().unwrap();
                self.uses_alloc |= path.starts_with("alloc::");
                Ok(format!("::{path}"))
            }
            Type::Named { name, arguments } if name.starts_with("@projection:") => {
                self.projection_type(name, arguments, span)
            }
            Type::Named { name, arguments } if name == "@tuple" => Ok(format!(
                "({})",
                arguments
                    .iter()
                    .map(|ty| self.native_type(ty, span))
                    .collect::<Result<Vec<_>, _>>()?
                    .join(", ")
            )),
            Type::Variable(id) => self.variables.get(id).cloned().ok_or_else(|| {
                error(
                    span,
                    "polymorphic local values need concrete annotations in Rust libraries",
                )
            }),
            _ if ty.callable_parts().is_some() => Err(error(
                span,
                "higher-order function types outside native library callback parameters need a first-class callable representation, which is not implemented yet",
            )),
            Type::Named { name, arguments } if name == "@ref" => {
                Ok(format!("&{}", self.native_type(&arguments[0], span)?))
            }
            Type::Named { name, arguments } if self.records.contains_key(name) => {
                let record = &self.records[name];
                let path = record.path();
                self.used_records.insert(name.clone());
                let arguments = arguments
                    .iter()
                    .map(|ty| self.native_type(ty, span))
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(format!("{path}{}", generic_arguments(&arguments)))
            }
            Type::Named { name, arguments } if arguments.is_empty() => {
                if name == "String" {
                    self.uses_alloc = true;
                    if self.no_std {
                        return Ok("::alloc::string::String".into());
                    }
                }
                crate::stdlib::builtin_type(name).and_then(|ty| ty.native_rust).map(str::to_owned).ok_or_else(|| error(span, format!("type `{ty}` is not supported by the initial Rust backend; source-defined types require --emit-rust-bin")))
            }
            _ => Err(error(
                span,
                format!(
                    "type `{ty}` is not supported by the initial Rust backend; source-defined types require --emit-rust-bin"
                ),
            )),
        }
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
        predicates: &[crate::infer::Predicate],
    ) -> Result<String, Diagnostic> {
        let mut variables = BTreeSet::new();
        type_variables(ty, &mut variables);
        for predicate in predicates {
            type_variables(&predicate.self_type, &mut variables);
            for ty in &predicate.arguments {
                type_variables(ty, &mut variables);
            }
        }
        self.variables = variables
            .into_iter()
            .enumerate()
            .map(|(index, id)| (id, format!("T{index}")))
            .collect();
        let mut bounds = predicates
            .iter()
            .map(|predicate| {
                let target = self.native_type(&predicate.self_type, binding.span)?;
                let bound =
                    self.trait_path(&predicate.trait_name, &predicate.arguments, binding.span)?;
                Ok(format!("{target}: {bound}"))
            })
            .collect::<Result<Vec<_>, Diagnostic>>()?;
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
            let rust_type = self.parameter_type(argument, parameter.span)?;
            let name = self.local();
            parameters.push(format!("{name}: {rust_type}"));
            if parameter.name != "_" {
                local.insert(parameter.name.clone(), Symbol::Local(name));
            }
            result_type = result;
        }
        let mut body = binding.value.as_ref();
        let mut stages = Vec::new();
        while let ExprKind::Function {
            parameters: stage_parameters,
            body: following,
            once,
        } = &body.kind
        {
            for parameter in stage_parameters {
                let Some((argument, result, _)) = result_type.callable_parts() else {
                    return Err(error(parameter.span, "expected an inferred callable stage"));
                };
                let native = self.parameter_type(argument, parameter.span)?;
                let name = self.local();
                parameters.push(format!("{name}: {native}"));
                if parameter.name != "_" {
                    local.insert(parameter.name.clone(), Symbol::Local(name.clone()));
                }
                stages.push((name, native, *once));
                result_type = result;
            }
            body = following;
        }
        let result_type = self.native_type(result_type, binding.span)?;
        let generics = generic_arguments(
            &self
                .variables
                .values()
                .cloned()
                .chain(self.callables.iter().map(|(name, _)| name.clone()))
                .collect::<Vec<_>>(),
        );
        bounds.extend(self.callables.iter().map(|(_, bound)| bound.clone()));
        let bounds = if bounds.is_empty() {
            String::new()
        } else {
            format!(" where {}", bounds.join(", "))
        };
        self.uses_callable_contracts |= !stages.is_empty();
        let mut body = self.expression(body, &local)?;
        for (name, native, once) in stages.iter().rev() {
            let contract = if *once { "consuming" } else { "reusable" };
            body = format!(
                "super::__arem_callable_contracts::{contract}(move |{name}: {native}| {{ {body} }})"
            );
        }
        for (name, _, _) in &stages {
            body = format!("({body})({name})");
        }
        Ok(format!(
            "    pub fn __arem_binding_{}{generics}({}) -> {result_type}{bounds} {{\n        {body}\n    }}\n",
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
        if self.module.generic_trait_methods.contains_key(&span)
            || self.module.trait_methods.contains_key(&span)
        {
            return Err(error(
                span,
                "first-class trait method values need a library callable adapter; fully apply the method or forward it through a named unary function",
            ));
        }
        if matches!(
            expression.kind,
            ExprKind::If { .. } | ExprKind::Match { .. }
        ) && self.expression_types[&span].callable_parts().is_some()
        {
            return Err(error(
                span,
                "runtime-selected callable values need a first-class library callable representation, which is not implemented yet",
            ));
        }
        match &expression.kind {
            ExprKind::Tuple(elements) => Ok(format!(
                "({})",
                elements
                    .iter()
                    .map(|element| self.expression(element, environment))
                    .collect::<Result<Vec<_>, _>>()?
                    .join(", ")
            )),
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
                Some(Symbol::Function(function)) if function.arity == 1 => {
                    self.calls.insert(*function);
                    Ok(function.path())
                }
                Some(Symbol::Function(_)) => Err(error(
                    span,
                    "first-class function values and partial applications are not supported by the initial Rust backend",
                )),
                Some(Symbol::Unsupported(declaration)) => Err(self.unsupported(declaration)),
                Some(Symbol::Constructor { nominal, variant }) => {
                    self.constructor(expression, nominal, *variant, None, environment)
                }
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
            ExprKind::Record { base, fields } => {
                self.record_expression(expression, base.as_deref(), fields, environment)
            }
            ExprKind::Field { value, name } => {
                let borrowed = matches!(&self.expression_types[&value.span], Type::Named { name, .. } if name == "@ref");
                let mut ty = &self.expression_types[&value.span];
                while let Type::Named { name, arguments } = ty {
                    if name != "@ref" {
                        break;
                    }
                    ty = &arguments[0];
                }
                let Type::Named { name: nominal, .. } = ty else {
                    unreachable!("checked record field")
                };
                let field_ty = &self.records[nominal]
                    .definition
                    .fields
                    .as_ref()
                    .unwrap()
                    .iter()
                    .find(|field| field.name == *name)
                    .unwrap()
                    .ty;
                let recursive = crate::infer::recursive_edge(field_ty, nominal);
                let value = self.expression(value, environment)?;
                let field = export_name(name, span)?;
                Ok(format!(
                    "{}{}({value}).{field}",
                    if borrowed { "&" } else { "" },
                    if recursive { "*" } else { "" }
                ))
            }
            ExprKind::Match { value, arms } => self.match_expression(value, arms, environment),
            ExprKind::LetBind { .. } => Err(error(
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
                let ty = &self.module.binding_types[&binding.span];
                if ty.callable_parts().is_some() {
                    let mut variables = BTreeSet::new();
                    type_variables(ty, &mut variables);
                    if variables.iter().any(|id| !self.variables.contains_key(id)) {
                        return Err(error(
                            binding.span,
                            "polymorphic local callable values need concrete annotations in Rust libraries",
                        ));
                    }
                }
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
        if let Some(method) = self.module.generic_trait_methods.get(&callee.span).cloned() {
            arguments.reverse();
            return self.trait_application(callee, &arguments, &method, environment);
        }
        if let Some(method) = self.module.trait_methods.get(&callee.span) {
            let function = self.method_functions[method];
            if arguments.len() != function.arity {
                return Err(error(
                    callee.span,
                    "trait methods must be fully applied in Rust libraries",
                ));
            }
            self.calls.insert(function);
            let arguments = arguments
                .into_iter()
                .rev()
                .map(|argument| self.expression(argument, environment))
                .collect::<Result<Vec<_>, _>>()?;
            return Ok(format!("{}({})", function.path(), arguments.join(", ")));
        }
        let Some(path) = callee.value_path() else {
            return Err(error(
                callee.span,
                "only named, fully applied function calls are supported by the initial Rust backend",
            ));
        };
        let function = match environment.get(&path.join(".")) {
            Some(Symbol::Constructor { nominal, variant }) => {
                if arguments.len() != 1 {
                    return Err(error(
                        expression.span,
                        "constructors must be fully applied in Rust libraries",
                    ));
                }
                return self.constructor(
                    expression,
                    nominal,
                    *variant,
                    Some(arguments[0]),
                    environment,
                );
            }
            Some(Symbol::Function(function)) => function,
            Some(Symbol::Unsupported(declaration)) => return Err(self.unsupported(declaration)),
            Some(Symbol::Local(name))
                if self.expression_types[&callee.span]
                    .callable_parts()
                    .is_some() =>
            {
                return self.callback_application(name, &arguments, environment);
            }
            Some(Symbol::Local(_)) => {
                return Err(error(callee.span, "expected a checked callable parameter"));
            }
            None => {
                return Err(error(
                    callee.span,
                    "trait method calls require the executable backend (--emit-rust-bin)",
                ));
            }
        };
        if arguments.len() < function.arity {
            return Err(error(
                expression.span,
                "partial function calls are not supported by the initial Rust backend",
            ));
        }
        self.calls.insert(*function);
        let extra = arguments.len() - function.arity;
        let inputs = arguments[extra..]
            .iter()
            .rev()
            .map(|argument| self.expression(argument, environment))
            .collect::<Result<Vec<_>, _>>()?;
        let code = format!("{}({})", function.path(), inputs.join(", "));
        self.callback_application(&code, &arguments[..extra], environment)
    }
}
