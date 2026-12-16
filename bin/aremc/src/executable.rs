//! Native typed executable lowering. Function templates are specialized at uses;
//! reusable closures and IO actions retain concrete argument and result types.
//! Recursive closures use typed factories with explicit immutable captures.
//! Polymorphic non-function values remain deferred.
//! IO and Monad methods are ordinary source definitions, not runtime intrinsics.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::rc::Rc;

use crate::diagnostic::Diagnostic;
use crate::infer::{CheckedPattern, MethodRef, Type};
use crate::lexer::Span;
use crate::project::{CheckedProject, ProjectError};
use crate::syntax::{Binding, Expr, ExprKind, ForeignDeclaration, Item, Parameter};

mod patterns;
mod recursion;
use recursion::{RecursiveFunction, SpecializationKey};

#[derive(Clone)]
enum Symbol {
    Value { name: String, ty: Type },
    Template(Rc<Definition>),
    Recursive(Rc<RecursiveFunction>),
    Constructor(String, usize),
    Foreign(Rc<ForeignDefinition>),
    TraitCaptures(String),
}

type Environment = BTreeMap<String, Symbol>;
type Substitutions = BTreeMap<u32, Type>;

struct Definition {
    module: PathBuf,
    binding: Binding,
    environment: Environment,
    substitutions: Substitutions,
}

struct ForeignDefinition {
    module: PathBuf,
    declaration: ForeignDeclaration,
}

pub fn emit_rust_bin(checked: &CheckedProject) -> Result<String, ProjectError> {
    let mut generator = Generator {
        checked,
        next: 0,
        depth: 0,
        exports: BTreeMap::new(),
        methods: BTreeMap::new(),
        recursive_functions: BTreeMap::new(),
        recursive_definitions: Vec::new(),
    };
    let mut statements = String::new();
    let mut main = None;
    for path in &checked.project.order {
        let source = &checked.project.modules[path];
        let mut environment = Environment::new();
        let mut own = Environment::new();
        for item in &source.syntax.items {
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
                    for (name, symbol) in &generator.exports[&source.dependencies[import_path]] {
                        if checked.modules[path].import_values[span].contains(name) {
                            environment.insert(name.clone(), symbol.clone());
                        }
                        environment
                            .insert(format!("{}.{name}", import_path.join(".")), symbol.clone());
                    }
                }
                Item::Open { span, .. } => {
                    return Err(generator.error(path, *span, "Rust imports are not implemented"));
                }
                Item::Let(binding) => {
                    let symbol = generator.binding(
                        path,
                        binding,
                        &environment,
                        &Substitutions::new(),
                        &mut statements,
                    )?;
                    if path == &checked.project.entry && binding.name == "main" {
                        main = Some(symbol.clone());
                    }
                    environment.insert(binding.name.clone(), symbol.clone());
                    if binding.public {
                        own.insert(binding.name.clone(), symbol);
                    } else {
                        own.remove(&binding.name);
                    }
                }
                Item::Type(declaration) => {
                    for (variant, constructor) in declaration.constructors.iter().enumerate() {
                        let nominal = checked.modules[path].type_names[&declaration.span].clone();
                        let symbol = Symbol::Constructor(nominal, variant);
                        environment.insert(constructor.name.clone(), symbol.clone());
                        if declaration.public && !declaration.opaque {
                            own.insert(constructor.name.clone(), symbol);
                        } else {
                            own.remove(&constructor.name);
                        }
                    }
                }
                Item::Foreign(declaration) => {
                    let symbol = Symbol::Foreign(Rc::new(ForeignDefinition {
                        module: path.clone(),
                        declaration: declaration.clone(),
                    }));
                    environment.insert(declaration.name.clone(), symbol.clone());
                    if declaration.public {
                        own.insert(declaration.name.clone(), symbol);
                    } else {
                        own.remove(&declaration.name);
                    }
                }
                Item::Trait(_) => {}
                Item::Impl(implementation) => {
                    for method in &implementation.methods {
                        let symbol = generator.binding(
                            path,
                            method,
                            &environment,
                            &Substitutions::new(),
                            &mut statements,
                        )?;
                        generator.methods.insert(
                            MethodRef {
                                module: path.clone(),
                                span: method.span,
                            },
                            symbol,
                        );
                    }
                }
            }
            // Public contracts are ordinary source definitions and may be used
            // by later strict initializers in their own defining module too.
            generator.exports.insert(path.clone(), own.clone());
        }
        generator.exports.insert(path.clone(), own);
    }
    let Some(Symbol::Value { name: main, .. }) = main else {
        return Err(generator.error(
            &checked.project.entry,
            Span { start: 0, end: 0 },
            "executable emission requires a main action of type IO<Unit>",
        ));
    };
    let io = Type::Named {
        name: "Core.IO.IO".into(),
        arguments: vec![Type::Named {
            name: "Unit".into(),
            arguments: vec![],
        }],
    };
    let runner = generator.standard("unsafe_perform_io")?;
    let runner_type = Type::Function(
        Box::new(io),
        Box::new(Type::Named {
            name: "Unit".into(),
            arguments: vec![],
        }),
    );
    let runner = generator.symbol(
        &checked.project.entry,
        Span { start: 0, end: 0 },
        &runner,
        &runner_type,
    )?;
    let declarations = generator.type_definitions()?;
    let recursive_definitions = generator.recursive_definitions.join("\n");
    Ok(format!(
        "// Generated by aremc. Native typed executable.\n{}\n{declarations}\n{recursive_definitions}\n#[allow(unused_variables, unused_braces, unused_parens)]\nfn main() -> ::std::process::ExitCode {{\nlet __result = (|| -> __arem::Outcome<()> {{\n{statements}\nlet __runner = {runner}; __runner({main}.as_ref().clone())?; Ok(())\n}})(); __arem::finish(__result)\n}}\n",
        include_str!("io_runtime.rs.txt")
    ))
}

struct Generator<'a> {
    checked: &'a CheckedProject,
    next: usize,
    depth: usize,
    exports: BTreeMap<PathBuf, Environment>,
    methods: BTreeMap<MethodRef, Symbol>,
    recursive_functions: BTreeMap<SpecializationKey, Rc<RecursiveFunction>>,
    recursive_definitions: Vec<String>,
}

impl Generator<'_> {
    fn standard(&self, name: &str) -> Result<Symbol, ProjectError> {
        self.exports
            .get(&PathBuf::from("Core/IO.arem"))
            .and_then(|exports| exports.get(name))
            .cloned()
            .ok_or_else(|| {
                self.error(
                    &self.checked.project.entry,
                    Span { start: 0, end: 0 },
                    format!("the standard IO library must export `{name}`"),
                )
            })
    }

    fn type_index(&self, name: &str) -> usize {
        self.checked
            .entry()
            .types
            .keys()
            .position(|candidate| candidate == name)
            .expect("checked nominal type")
    }

    fn type_definitions(&self) -> Result<String, ProjectError> {
        let mut output = String::new();
        for (index, (_, definition)) in self.checked.entry().types.iter().enumerate() {
            if definition.rust.is_some() || definition.constructors.is_empty() {
                continue;
            }
            let substitutions = definition
                .parameters
                .iter()
                .enumerate()
                .map(|(i, id)| {
                    (
                        *id,
                        Type::Named {
                            name: format!("@native:T{i}"),
                            arguments: vec![],
                        },
                    )
                })
                .collect();
            let parameters = (0..definition.parameters.len())
                .map(|i| format!("T{i}: Clone + 'static"))
                .collect::<Vec<_>>();
            let generic = if parameters.is_empty() {
                String::new()
            } else {
                format!("<{}>", parameters.join(", "))
            };
            let tuple = (0..definition.parameters.len())
                .map(|i| format!("T{i},"))
                .collect::<String>();
            let mut variants = String::new();
            for (variant, constructor) in definition.constructors.iter().enumerate() {
                let field = if let Some(payload) = &constructor.payload {
                    format!(
                        "__payload: {},",
                        self.native(
                            &self.checked.project.entry,
                            Span { start: 0, end: 0 },
                            &substitute(payload, &substitutions)
                        )?
                    )
                } else {
                    String::new()
                };
                variants.push_str(&format!(
                    "V{variant} {{ {field} __marker: ::std::marker::PhantomData<({tuple})> }},"
                ));
            }
            output.push_str(&format!("#[allow(dead_code)]\n#[derive(Clone)]\nenum __AremType{index}{generic} {{ {variants} }}\n"));
        }
        Ok(output)
    }

    fn foreign_closure(
        &mut self,
        definition: &ForeignDefinition,
        ty: &Type,
        arguments: &[(String, Type)],
    ) -> Result<String, ProjectError> {
        let module = &definition.module;
        let span = definition.declaration.span;
        if let Type::Function(argument, result) = ty {
            let parameter = self.fresh();
            let mut following = arguments.to_vec();
            following.push((parameter.clone(), argument.as_ref().clone()));
            let body = self.foreign_closure(definition, result, &following)?;
            let captures = arguments
                .iter()
                .map(|(name, _)| format!("let {name} = {name}.clone();"))
                .collect::<String>();
            let native = self.native(module, span, ty)?;
            let argument = self.native(module, span, argument)?;
            return Ok(format!(
                "{{ {captures} let __foreign: {native} = ::std::rc::Rc::new(move |{parameter}: {argument}| {{ let {parameter} = ::std::rc::Rc::new({parameter}); Ok({body}) }}); __foreign }}"
            ));
        }
        let Type::Named {
            arguments: result, ..
        } = ty
        else {
            unreachable!()
        };
        let result = &result[0];
        let nullary = arguments.len() == 1
            && matches!(&arguments[0].1,Type::Named { name, .. } if name == "Unit");
        let args = if nullary {
            String::new()
        } else {
            arguments
                .iter()
                .map(|(name, _)| format!("{name}.as_ref().clone()"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let mut call = format!("{}({args})", definition.declaration.rust);
        if let Some(error) = self.checked.modules[module].foreign_errors.get(&span) {
            let Type::Named { name, .. } = error else {
                unreachable!()
            };
            let raw = self.checked.entry().types[name].rust.as_ref().unwrap();
            let relative = module
                .strip_prefix(&self.checked.project.source_root)
                .unwrap_or(module);
            let origin = format!(
                "{}:{} ({})",
                relative.display(),
                span.start,
                definition.declaration.rust
            );
            call = format!(
                "{call}.map_err(|__error: {raw}| __arem::Thrown::foreign(__error, {origin:?}))?"
            );
        }
        if let Type::Named { name, .. } = result
            && self
                .checked
                .entry()
                .types
                .get(name)
                .is_some_and(|definition| definition.rust.is_some())
        {
            call = format!("::std::rc::Rc::new({call})");
        }
        let captures = arguments
            .iter()
            .map(|(name, _)| format!("let {name} = {name}.clone();"))
            .collect::<String>();
        let thunk_type = Type::Function(
            Box::new(Type::Named {
                name: "Unit".into(),
                arguments: vec![],
            }),
            Box::new(result.clone()),
        );
        let native_thunk = self.native(module, span, &thunk_type)?;
        let defer_type = Type::Function(Box::new(thunk_type), Box::new(ty.clone()));
        let defer = self.standard("defer")?;
        let defer = self.symbol(module, span, &defer, &defer_type)?;
        Ok(format!(
            "{{ {captures} let __defer = {defer}; let __thunk: {native_thunk} = ::std::rc::Rc::new(move |_: ()| Ok({call})); __defer(__thunk)? }}"
        ))
    }

    fn fresh(&mut self) -> String {
        let name = format!("__value_{}", self.next);
        self.next += 1;
        name
    }

    fn error(&self, module: &PathBuf, span: Span, message: impl Into<String>) -> ProjectError {
        self.checked.project.modules[module].error(Diagnostic {
            span,
            message: message.into(),
        })
    }

    fn ty(&self, module: &PathBuf, span: Span, substitutions: &Substitutions) -> Type {
        let ty = substitute(
            &self.checked.modules[module].expression_types[&span],
            substitutions,
        );
        crate::infer::normalize_type(&ty, &self.checked.entry().traits, &self.checked.entry().trait_instances)
            .expect("checked executable projection normalization")
    }

    fn native(&self, module: &PathBuf, span: Span, ty: &Type) -> Result<String, ProjectError> {
        let normalized = crate::infer::normalize_type(ty, &self.checked.entry().traits, &self.checked.entry().trait_instances)
            .map_err(|message| self.error(module, span, message))?;
        let ty = &normalized;
        match ty {
            Type::Function(a, b) => Ok(format!("__arem::Function<{}, {}>", self.native(module, span, a)?, self.native(module, span, b)?)),
            Type::Named { name, .. } if name.starts_with("@native:") => Ok(name[8..].into()),
            Type::Named { name, arguments } if self.checked.entry().types.contains_key(name) => {
                let definition = &self.checked.entry().types[name];
                if let Some(rust) = &definition.rust { return Ok(format!("::std::rc::Rc<{rust}>")); }
                let index = self.type_index(name);
                let arguments = arguments.iter().map(|ty| self.native(module,span,ty)).collect::<Result<Vec<_>,_>>()?;
                Ok(format!("__AremType{index}{}", if arguments.is_empty() { String::new() } else { format!("<{}>",arguments.join(", ")) }))
            }
            Type::Named { name, arguments } if arguments.is_empty() => crate::stdlib::builtin_type(name)
                .and_then(|ty| ty.native_rust).map(str::to_owned)
                .ok_or_else(|| self.error(module, span, format!("no native executable representation for {ty}"))),
            _ => Err(self.error(module, span, format!("native executable lowering needs a concrete type, found {ty}; annotate unconstrained parameters or values (polymorphic value initializers are not supported yet)"))),
        }
    }

    fn binding(
        &mut self,
        module: &PathBuf,
        binding: &Binding,
        environment: &Environment,
        substitutions: &Substitutions,
        statements: &mut String,
    ) -> Result<Symbol, ProjectError> {
        // Resolved trait methods are definition-site dependencies just like
        // imported functions. Retain their immutable captures even when the
        // caller cannot name a method's private source bindings.
        let mut captured = environment.clone();
        for (span, method) in &self.checked.modules[module].generic_trait_methods {
            if binding.span.start <= span.start && span.end <= binding.span.end {
                captured.insert(format!("@trait_capture:{}", span.start), Symbol::TraitCaptures(method.trait_name.clone()));
            }
        }
        for (span, method) in &self.checked.modules[module].trait_methods {
            if binding.span.start <= span.start && span.end <= binding.span.end {
                captured.insert(
                    format!("@trait_method:{}", span.start),
                    self.methods[method].clone(),
                );
            }
        }
        let environment = &captured;
        if !binding.parameters.is_empty() || function_expression(&binding.value) {
            return Ok(Symbol::Template(Rc::new(Definition {
                module: module.clone(),
                binding: binding.clone(),
                environment: environment.clone(),
                substitutions: substitutions.clone(),
            })));
        }
        let ty = substitute(
            &self.checked.modules[module].binding_types[&binding.span],
            substitutions,
        );
        let native = self.native(module, binding.span, &ty)?;
        let value = self.expression(module, &binding.value, environment, substitutions)?;
        let variable = self.fresh();
        statements.push_str(&format!(
            "let {variable}: ::std::rc::Rc<{native}> = ::std::rc::Rc::new({value});\n"
        ));
        Ok(Symbol::Value { name: variable, ty })
    }

    fn symbol(
        &mut self,
        module: &PathBuf,
        span: Span,
        symbol: &Symbol,
        ty: &Type,
    ) -> Result<String, ProjectError> {
        match symbol {
            Symbol::TraitCaptures(_) => Err(self.error(module, span, "internal trait capture cannot be used as a value")),
            Symbol::Value { name, .. } => Ok(format!("{name}.as_ref().clone()")),
            Symbol::Recursive(function) => {
                if &function.ty != ty {
                    return Err(self.error(
                        module,
                        span,
                        "recursive calls must use the same concrete specialization",
                    ));
                }
                Ok(function.construct())
            }
            Symbol::Constructor(name, variant) => {
                let index = self.type_index(name);
                if let Type::Function(argument, _) = ty {
                    let native = self.native(module, span, ty)?;
                    let argument = self.native(module, span, argument)?;
                    Ok(format!(
                        "{{ let __constructor: {native} = ::std::rc::Rc::new(|__payload: {argument}| Ok(__AremType{index}::V{variant} {{ __payload, __marker: ::std::marker::PhantomData }})); __constructor }}"
                    ))
                } else {
                    Ok(format!(
                        "__AremType{index}::V{variant} {{ __marker: ::std::marker::PhantomData }}"
                    ))
                }
            }
            Symbol::Foreign(definition) => self.foreign_closure(definition, ty, &[]),
            Symbol::Template(definition) => {
                if self.depth >= 128 {
                    return Err(self.error(
                        module,
                        span,
                        "executable specialization nesting limit exceeded",
                    ));
                }
                let template = substitute(
                    &self.checked.modules[&definition.module].binding_types
                        [&definition.binding.span],
                    &definition.substitutions,
                );
                let mut substitutions = definition.substitutions.clone();
                loop {
                    let before = substitutions.clone();
                    let normalized = crate::infer::normalize_type(&substitute(&template, &substitutions), &self.checked.entry().traits, &self.checked.entry().trait_instances)
                        .map_err(|message| self.error(module, span, message))?;
                    specialize(&normalized, ty, &mut substitutions);
                    if before == substitutions { break; }
                }
                self.depth += 1;
                let result = if definition.binding.recursive {
                    self.recursive_function(definition, &substitutions, ty)
                } else if definition.binding.parameters.is_empty() {
                    self.expression(
                        &definition.module,
                        &definition.binding.value,
                        &definition.environment,
                        &substitutions,
                    )
                } else {
                    self.closure(
                        &definition.module,
                        &definition.binding.parameters,
                        &definition.binding.value,
                        &definition.environment,
                        &substitutions,
                        ty,
                    )
                };
                self.depth -= 1;
                result
            }
        }
    }

    fn closure(
        &mut self,
        module: &PathBuf,
        parameters: &[Parameter],
        body: &Expr,
        environment: &Environment,
        substitutions: &Substitutions,
        ty: &Type,
    ) -> Result<String, ProjectError> {
        if parameters.is_empty() {
            return self.expression(module, body, environment, substitutions);
        }
        let Type::Function(argument, result) = ty else {
            unreachable!()
        };
        let parameter = self.fresh();
        let mut local = environment.clone();
        if parameters[0].name != "_" {
            local.insert(
                parameters[0].name.clone(),
                Symbol::Value {
                    name: parameter.clone(),
                    ty: argument.as_ref().clone(),
                },
            );
        }
        let code = self.closure(
            module,
            &parameters[1..],
            body,
            &local,
            substitutions,
            result,
        )?;
        // Clone only concrete runtime bindings; templates remain compile-time
        // definitions. Names are hygienic, so aliases must be deduplicated.
        let mut captured_values = BTreeMap::new();
        collect_captures(self, environment, &mut captured_values, &mut BTreeSet::new());
        let captures = captured_values
            .into_keys()
            .map(|name| format!("let {name} = {name}.clone();"))
            .collect::<String>();
        let native = self.native(module, body.span, ty)?;
        let argument = self.native(module, parameters[0].span, argument)?;
        Ok(format!(
            "{{ {captures} let __closure: {native} = ::std::rc::Rc::new(move |{parameter}: {argument}| {{ let {parameter} = ::std::rc::Rc::new({parameter}); Ok({code}) }}); __closure }}"
        ))
    }

    fn expression(
        &mut self,
        module: &PathBuf,
        expression: &Expr,
        environment: &Environment,
        substitutions: &Substitutions,
    ) -> Result<String, ProjectError> {
        let span = expression.span;
        match &expression.kind {
            ExprKind::Number(value) => {
                let Type::Named { name, .. } = self.ty(module, span, substitutions) else {
                    unreachable!("concrete numeric literal")
                };
                value
                    .rust_literal(crate::numeric::NumericType::from_name(&name).unwrap())
                    .map_err(|message| self.error(module, span, message))
            }
            ExprKind::String(value) => Ok(format!("::std::string::String::from({value:?})")),
            ExprKind::Character(value) => Ok(format!("{value:?}")),
            ExprKind::Boolean(value) => Ok(value.to_string()),
            ExprKind::Unit => Ok("()".into()),
            ExprKind::Name(path) => {
                let ty = self.ty(module, span, substitutions);
                if let Some(method) = self.checked.modules[module].generic_trait_methods.get(&span) {
                    let self_type = crate::infer::normalize_type(&substitute(&method.self_type, substitutions), &self.checked.entry().traits, &self.checked.entry().trait_instances)
                        .map_err(|message| self.error(module, span, message))?;
                    let Type::Named { name: target, arguments } = &self_type else {
                        return Err(self.error(module, span, format!("trait specialization needs concrete Self, found {self_type}")));
                    };
                    let trait_arguments = method.arguments.iter().map(|ty| crate::infer::normalize_type(&substitute(ty, substitutions), &self.checked.entry().traits, &self.checked.entry().trait_instances)).collect::<Result<Vec<_>,_>>().map_err(|message| self.error(module, span, message))?;
                    let instance = self.checked.entry().trait_instances.get(&(method.trait_name.clone(), target.clone(), trait_arguments))
                        .filter(|_| arguments.is_empty())
                        .ok_or_else(|| self.error(module, span, format!("no executable implementation of {} for {self_type}", method.trait_name)))?;
                    let reference = &instance.methods[&method.method];
                    let symbol = self.methods.get(reference).cloned()
                        .ok_or_else(|| self.error(module, span, "trait implementation is not initialized before this use"))?;
                    self.symbol(module, span, &symbol, &ty)
                } else if let Some(method) = self.checked.modules[module].trait_methods.get(&span) {
                    let symbol = self.methods[method].clone();
                    self.symbol(module, span, &symbol, &ty)
                } else {
                    self.symbol(module, span, &environment[&path.join(".")], &ty)
                }
            }
            ExprKind::Apply { function, argument } => {
                let function = self.expression(module, function, environment, substitutions)?;
                let argument = self.expression(module, argument, environment, substitutions)?;
                let temporary = self.fresh();
                Ok(format!(
                    "{{ let {temporary} = {function}; {temporary}({argument})? }}"
                ))
            }
            ExprKind::Function { parameters, body, .. } => {
                let ty = self.ty(module, span, substitutions);
                self.closure(module, parameters, body, environment, substitutions, &ty)
            }
            ExprKind::Let { binding, body } => {
                let mut statements = String::new();
                let symbol =
                    self.binding(module, binding, environment, substitutions, &mut statements)?;
                let mut local = environment.clone();
                local.insert(binding.name.clone(), symbol);
                let body = self.expression(module, body, &local, substitutions)?;
                Ok(format!("{{ {statements} {body} }}"))
            }
            ExprKind::LetBind {
                parameter,
                action,
                body,
                ..
            } => {
                let action_ty = self.ty(module, action.span, substitutions);
                let Type::Named { arguments, .. } = action_ty else {
                    unreachable!()
                };
                let continuation_ty = Type::Function(
                    Box::new(arguments[0].clone()),
                    Box::new(self.ty(module, body.span, substitutions)),
                );
                let bind_ty = Type::Function(
                    Box::new(self.ty(module, action.span, substitutions)),
                    Box::new(Type::Function(
                        Box::new(continuation_ty.clone()),
                        Box::new(self.ty(module, body.span, substitutions)),
                    )),
                );
                let method = &self.checked.modules[module].bind_methods[&span];
                let symbol = self.methods[method].clone();
                let bind = self.symbol(module, span, &symbol, &bind_ty)?;
                let action = self.expression(module, action, environment, substitutions)?;
                let continuation = self.closure(
                    module,
                    std::slice::from_ref(parameter),
                    body,
                    environment,
                    substitutions,
                    &continuation_ty,
                )?;
                let function = self.fresh();
                let partial = self.fresh();
                Ok(format!(
                    "{{ let {function} = {bind}; let {partial} = {function}({action})?; {partial}({continuation})? }}"
                ))
            }
            ExprKind::Match { value, arms } => {
                self.match_expression(module, value, arms, environment, substitutions)
            }
            ExprKind::If {
                condition,
                then_branch,
                else_branch,
            } => {
                let condition = self.expression(module, condition, environment, substitutions)?;
                let yes = self.expression(module, then_branch, environment, substitutions)?;
                let no = self.expression(module, else_branch, environment, substitutions)?;
                let temporary = self.fresh();
                Ok(format!(
                    "{{ let {temporary} = {condition}; if {temporary} {{ {yes} }} else {{ {no} }} }}"
                ))
            }
            ExprKind::Unary { operator, operand } => {
                let operand = self.expression(module, operand, environment, substitutions)?;
                if operator == "-" {
                    Ok(crate::numeric::rust_negation(&operand))
                } else {
                    Ok(operand)
                }
            }
            ExprKind::Binary {
                operator,
                left,
                right,
            } => {
                let left = self.expression(module, left, environment, substitutions)?;
                let right = self.expression(module, right, environment, substitutions)?;
                if let Some(expression) = crate::numeric::rust_arithmetic(operator, &left, &right) {
                    Ok(expression)
                } else {
                    let operator = match operator.as_str() {
                        "=" => "==",
                        "<>" => "!=",
                        other => other,
                    };
                    Ok(format!("({left} {operator} {right})"))
                }
            }
            ExprKind::Annotated { expression, .. } => {
                self.expression(module, expression, environment, substitutions)
            }
        }
    }
}

fn function_expression(expression: &Expr) -> bool {
    match &expression.kind {
        ExprKind::Function { .. } => true,
        ExprKind::Annotated { expression, .. } => function_expression(expression),
        _ => false,
    }
}

fn collect_captures(
    generator: &Generator<'_>,
    environment: &Environment,
    values: &mut BTreeMap<String, Type>,
    visited: &mut BTreeSet<usize>,
) {
    for symbol in environment.values() {
        match symbol {
            Symbol::Value { name, ty } => {
                values.insert(name.clone(), ty.clone());
            }
            Symbol::Recursive(function) => {
                values.extend(function.captures.clone());
            }
            Symbol::Template(definition) if visited.insert(Rc::as_ptr(definition) as usize) => {
                collect_captures(generator, &definition.environment, values, visited);
            }
            Symbol::TraitCaptures(trait_name) => {
                for ((name, _, _), instance) in &generator.checked.entry().trait_instances {
                    if name == trait_name {
                        for method in instance.methods.values() {
                            if let Some(symbol) = generator.methods.get(method) {
                                collect_captures(generator, &BTreeMap::from([("@method".into(), symbol.clone())]), values, visited);
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

fn substitute(ty: &Type, substitutions: &Substitutions) -> Type {
    match ty {
        Type::Variable(id) => substitutions
            .get(id)
            .filter(|other| *other != ty)
            .map_or_else(|| ty.clone(), |other| substitute(other, substitutions)),
        Type::Named { name, arguments } => Type::Named {
            name: name.clone(),
            arguments: arguments
                .iter()
                .map(|ty| substitute(ty, substitutions))
                .collect(),
        },
        Type::Function(a, b) => Type::Function(
            Box::new(substitute(a, substitutions)),
            Box::new(substitute(b, substitutions)),
        ),
    }
}

fn specialize(template: &Type, actual: &Type, substitutions: &mut Substitutions) {
    match (template, actual) {
        (Type::Variable(id), actual) if template != actual => {
            substitutions.insert(*id, actual.clone());
        }
        (
            Type::Named {
                name: a_name,
                arguments: a,
            },
            Type::Named {
                name: b_name,
                arguments: b,
            },
        ) if a_name == b_name => {
            for (a, b) in a.iter().zip(b) {
                specialize(a, b, substitutions);
            }
        }
        (Type::Function(a, b), Type::Function(c, d)) => {
            specialize(a, c, substitutions);
            specialize(b, d, substitutions);
        }
        _ => {}
    }
}
