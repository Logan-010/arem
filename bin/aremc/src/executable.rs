//! Native typed executable lowering. Function templates are specialized at uses;
//! reusable closures and IO actions retain concrete argument and result types.
//! Recursive closures use typed factories with explicit immutable captures.
//! Polymorphic callable aliases and partials retain typed, strictly initialized
//! staging recipes. Polymorphic non-function values remain deferred.
//! IO and Monad methods are ordinary source definitions, not runtime intrinsics.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::rc::Rc;

use crate::diagnostic::Diagnostic;
use crate::infer::{CheckedPattern, MethodRef, Type};
use crate::lexer::Span;
use crate::project::{CheckedProject, ProjectError};
use crate::syntax::{Binding, Expr, ExprKind, ForeignDeclaration, Item, Parameter};

mod bridges;
mod higher_order;
mod outlives;
mod patterns;
mod records;
use higher_order::StagedFunction;
mod recursion;
use recursion::{RecursiveFunction, SpecializationKey};

#[derive(Clone)]
enum Symbol {
    Staged(Rc<StagedFunction>),
    Value {
        name: String,
        ty: Type,
    },
    Template(Rc<Definition>),
    Recursive(Rc<RecursiveFunction>),
    Constructor(String, usize),
    Foreign(Rc<ForeignDefinition>),
    TraitCaptures(String),
    Bridge {
        trait_name: String,
        target: String,
        arguments: Vec<Type>,
        method: String,
    },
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
        bounded_functions: BTreeMap::new(),
        bounded_definitions: Vec::new(),
        lifetime: "'_".into(),
        named_lifetimes: BTreeMap::new(),
        value_aliases: BTreeMap::new(),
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
                    public,
                    rust: false,
                    span,
                    ..
                } => {
                    let selected = &checked.modules[path].import_values[span];
                    for (name, symbol) in &generator.exports[&source.dependencies[import_path]] {
                        if selected.contains(name) {
                            environment.insert(name.clone(), symbol.clone());
                            if *public {
                                own.insert(name.clone(), symbol.clone());
                            }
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
    let bridge_definitions = generator.bridge_definitions()?;
    let recursive_definitions = generator.recursive_definitions.join("\n");
    let bounded_definitions = generator.bounded_definitions.join("\n");
    Ok(format!(
        "// Generated by aremc. Native typed executable.\nextern crate alloc;\n#[allow(dead_code)] mod __arem {{\npub type Function<'env, A, B> = ::alloc::boxed::Box<dyn Fn(A) -> B + 'env>;\npub type Once<'env, A, B> = ::alloc::boxed::Box<dyn FnOnce(A) -> B + 'env>;\n{}\n{}\n}}\n#[allow(dead_code)] struct __AremOnce;\n{declarations}\n{bridge_definitions}\n{recursive_definitions}\n{bounded_definitions}\n#[allow(unused_variables, unused_braces, unused_parens)]\nfn main() {{\n{statements}\nlet __runner = {runner}; __runner({main});\n}}\n",
        include_str!("io_type.rs.txt"),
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
    bounded_functions: BTreeMap<(SpecializationKey, usize), String>,
    bounded_definitions: Vec<String>,
    lifetime: String,
    named_lifetimes: BTreeMap<u32, String>,
    value_aliases: BTreeMap<String, String>,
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

    fn type_definitions(&mut self) -> Result<String, ProjectError> {
        let saved_lifetime = std::mem::replace(&mut self.lifetime, "'env".into());
        let mut output = String::new();
        for (index, (nominal, definition)) in self.checked.entry().types.iter().enumerate() {
            if matches!(
                nominal.as_str(),
                crate::stdlib::RESULT_TYPE | crate::stdlib::IO_TYPE
            ) || definition.rust.is_some()
                || (definition.constructors.is_empty() && definition.fields.is_none())
            {
                continue;
            }
            // Named record borrows are independent of the backend's implicit
            // environment lifetime used for closures and elided references.
            let names = (0..definition.parameters.len())
                .map(|index| {
                    if index < definition.lifetime_count {
                        format!("'field{index}")
                    } else {
                        format!("T{index}")
                    }
                })
                .collect::<Vec<_>>();
            let substitutions = definition
                .parameters
                .iter()
                .zip(&names)
                .map(|(id, name)| {
                    (
                        *id,
                        Type::Named {
                            name: format!("@native:{name}"),
                            arguments: vec![],
                        },
                    )
                })
                .collect();
            let parameters = names
                .iter()
                .enumerate()
                .map(|(index, name)| {
                    if index < definition.lifetime_count {
                        name.clone()
                    } else {
                        format!("{name}: 'env")
                    }
                })
                .collect::<Vec<_>>();
            let generic = format!(
                "<'env{}>",
                if parameters.is_empty() {
                    String::new()
                } else {
                    format!(", {}", parameters.join(", "))
                }
            );
            let outlives = crate::codegen::rust_outlives(&definition.outlives, &names);
            let tuple = names
                .iter()
                .enumerate()
                .map(|(index, name)| {
                    if index < definition.lifetime_count {
                        format!("&{name} (),")
                    } else {
                        format!("{name},")
                    }
                })
                .collect::<String>();
            if let Some(fields) = &definition.fields {
                let mut members = String::new();
                for (field, definition) in fields.iter().enumerate() {
                    let module = &self.checked.project.entry;
                    let span = Span { start: 0, end: 0 };
                    let ty = substitute(&definition.ty, &substitutions);
                    let native = if let Some(lifetime) = &definition.callable_lifetime {
                        let lifetime =
                            self.native(module, span, &substitute(lifetime, &substitutions))?;
                        self.native_callable(module, span, &ty, &lifetime)?
                    } else {
                        self.native(module, span, &ty)?
                    };
                    let native = if crate::infer::recursive_edge(&definition.ty, nominal) {
                        format!("::alloc::boxed::Box<{native}>")
                    } else {
                        native
                    };
                    members.push_str(&format!("__field{field}: {native},"));
                }
                output.push_str(&format!("#[allow(dead_code)]\nstruct __AremType{index}{generic}{outlives} {{ {members} __marker: ::std::marker::PhantomData<(&'env (), ({tuple}))> }}\n"));
                continue;
            }
            let mut variants = String::new();
            for (variant, constructor) in definition.constructors.iter().enumerate() {
                let field = if let Some(payload) = &constructor.payload {
                    let native = self.native(
                        &self.checked.project.entry,
                        Span { start: 0, end: 0 },
                        &substitute(payload, &substitutions),
                    )?;
                    let native = if crate::infer::recursive_edge(payload, nominal) {
                        format!("::alloc::boxed::Box<{native}>")
                    } else {
                        native
                    };
                    format!("__payload: {native},")
                } else {
                    String::new()
                };
                variants.push_str(&format!("V{variant} {{ {field} __marker: ::std::marker::PhantomData<(&'env (), ({tuple}))> }},"));
            }
            output.push_str(&format!(
                "#[allow(dead_code)]\nenum __AremType{index}{generic}{outlives} {{ {variants} }}\n"
            ));
        }
        self.lifetime = saved_lifetime;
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
        if let Some((argument, result, _)) = ty.callable_parts() {
            let parameter = self.fresh();
            let mut following = arguments.to_vec();
            following.push((parameter.clone(), argument.clone()));
            let body = self.foreign_closure(definition, result, &following)?;
            let native = self.native(module, span, ty)?;
            let argument = self.native(module, span, argument)?;
            return Ok(format!(
                "{{ let __foreign: {native} = ::std::boxed::Box::new(move |{parameter}: {argument}| {{ {body} }}); __foreign }}"
            ));
        }
        let nullary = arguments.len() == 1
            && matches!(&arguments[0].1,Type::Named { name, .. } if name == "Unit");
        let args = if nullary {
            String::new()
        } else {
            arguments
                .iter()
                .map(|(name, _)| name.clone())
                .collect::<Vec<_>>()
                .join(", ")
        };
        if definition.declaration.pure {
            let (argument, result) = crate::infer::pure_scalar_signature(
                &self.checked.modules[module].binding_types[&span],
            )
            .expect("checked pure scalar signature");
            return Ok(crate::codegen::pure_scalar_call(
                &definition.declaration.rust,
                argument,
                result,
                &args,
            ));
        }
        let Type::Named {
            arguments: result, ..
        } = ty
        else {
            unreachable!()
        };
        let result = &result[0];
        let call = format!("{}({args})", definition.declaration.rust);
        let thunk_type = Type::once(
            Type::Named {
                name: "Unit".into(),
                arguments: vec![],
            },
            result.clone(),
        );
        let native_thunk = self.native(module, span, &thunk_type)?;
        let defer_type = Type::Function(Box::new(thunk_type), Box::new(ty.clone()));
        let defer = self.standard("defer")?;
        let defer = self.symbol(module, span, &defer, &defer_type)?;
        Ok(format!(
            "{{ let __defer = {defer}; let __thunk: {native_thunk} = ::std::boxed::Box::new(move |_: ()| {call}); __defer(__thunk) }}"
        ))
    }

    fn fresh(&mut self) -> String {
        let name = format!("__value_{}", self.next);
        self.next += 1;
        name
    }

    fn value_place(&self, name: &str) -> String {
        self.value_aliases
            .get(name)
            .cloned()
            .unwrap_or_else(|| name.into())
    }

    fn native_copy(ty: &Type) -> bool {
        if let Type::Named { name, arguments } = ty
            && name == "@tuple"
        {
            return arguments.iter().all(Self::native_copy);
        }
        matches!(ty, Type::Named { name, arguments } if name == "@ref" || (arguments.is_empty() && (crate::numeric::NumericType::from_name(name).is_some() || ["Bool", "Char", "Unit"].contains(&name.as_str()))))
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
        crate::infer::normalize_type(
            &ty,
            &self.checked.entry().traits,
            &self.checked.entry().trait_instances,
        )
        .expect("checked executable projection normalization")
    }

    fn native(&self, module: &PathBuf, span: Span, ty: &Type) -> Result<String, ProjectError> {
        let normalized = crate::infer::normalize_type(
            ty,
            &self.checked.entry().traits,
            &self.checked.entry().trait_instances,
        )
        .map_err(|message| self.error(module, span, message))?;
        let ty = &normalized;
        match ty {
            Type::Named { name, arguments } if name == crate::stdlib::IO_TYPE => Ok(format!("__arem::IO<__arem::Once<{}, (), {}>>", self.lifetime, self.native(module, span, &arguments[0])?)),
            Type::Named { name, arguments } if name == crate::stdlib::RESULT_TYPE => Ok(format!("::core::result::Result<{}, {}>", self.native(module, span, &arguments[0])?, self.native(module, span, &arguments[1])?)),
            Type::Named { name, arguments } if name == "@tuple" => Ok(format!("({})", arguments.iter().map(|ty| self.native(module, span, ty)).collect::<Result<Vec<_>, _>>()?.join(", "))),
            _ if ty.callable_parts().is_some() => self.native_callable(module, span, ty, &self.lifetime),
            Type::Named { name, arguments } if name == "@ref" => {
                let lifetime = arguments.get(1)
                    .map(|argument| self.native(module, span, argument))
                    .transpose()?.unwrap_or_else(|| self.lifetime.clone());
                Ok(format!("&{lifetime} {}", self.native(module, span, &arguments[0])?))
            }
            Type::Named { name, arguments } if name == "@lifetime" => {
                // Record declarations substitute named Rust lifetimes; a
                // specialized use lets Rust infer the region from its values.
                if let Type::Variable(id) = arguments[0] {
                    Ok(self.named_lifetimes.get(&id).unwrap_or(&self.lifetime).clone())
                } else {
                    self.native(module, span, &arguments[0])
                }
            }
            Type::Named { name, .. } if name.starts_with("@native:") => Ok(name[8..].into()),
            Type::Named { name, arguments } if self.checked.entry().types.contains_key(name) => {
                let definition = &self.checked.entry().types[name];
                let arguments = arguments.iter().map(|ty| self.native(module,span,ty)).collect::<Result<Vec<_>,_>>()?;
                if let Some(rust) = &definition.rust {
                    return if arguments.is_empty() {
                        Ok(rust.clone())
                    } else {
                        Ok(format!("{rust}<{}>", arguments.join(", ")))
                    };
                }
                let index = self.type_index(name);
                Ok(format!("__AremType{index}<{}{}>", self.lifetime, if arguments.is_empty() { String::new() } else { format!(", {}", arguments.join(", ")) }))
            }
            Type::Named { name, arguments } if arguments.is_empty() => crate::stdlib::builtin_type(name)
                .and_then(|ty| ty.native_rust).map(str::to_owned)
                .ok_or_else(|| self.error(module, span, format!("no native executable representation for {ty}"))),
            _ => Err(self.error(module, span, format!("native executable lowering needs a concrete type, found {ty}; annotate unconstrained parameters or values (non-callable polymorphic values still need concrete annotations)"))),
        }
    }

    fn native_callable(
        &self,
        module: &PathBuf,
        span: Span,
        ty: &Type,
        lifetime: &str,
    ) -> Result<String, ProjectError> {
        let (argument, result, once) = ty.callable_parts().expect("checked callable type");
        let kind = if once { "Once" } else { "Function" };
        let argument = self.native(module, span, argument)?;
        let result = self.native(module, span, result)?;
        Ok(format!("__arem::{kind}<{lifetime}, {argument}, {result}>"))
    }

    fn binding(
        &mut self,
        module: &PathBuf,
        binding: &Binding,
        environment: &Environment,
        substitutions: &Substitutions,
        statements: &mut String,
    ) -> Result<Symbol, ProjectError> {
        if !binding.outlives.is_empty() && binding.parameters.is_empty() {
            return Err(self.error(
                module,
                binding.span,
                "executable functions with outlives bounds must declare their parameters",
            ));
        }
        // Resolved trait methods are definition-site dependencies just like
        // imported functions. Retain their immutable captures even when the
        // caller cannot name a method's private source bindings.
        let mut captured = environment.clone();
        for (span, method) in &self.checked.modules[module].generic_trait_methods {
            if binding.span.start <= span.start && span.end <= binding.span.end {
                captured.insert(
                    format!("@trait_capture:{}", span.start),
                    Symbol::TraitCaptures(method.trait_name.clone()),
                );
            }
        }
        for (span, target) in &self.checked.modules[module].bind_methods {
            if *target == crate::infer::BindTarget::Generic
                && binding.span.start <= span.start
                && span.end <= binding.span.end
            {
                captured.insert(
                    format!("@trait_capture:{}", span.start),
                    Symbol::TraitCaptures("Core.Monad.Monad".into()),
                );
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
        let binding_type = substitute(
            &self.checked.modules[module].binding_types[&binding.span],
            substitutions,
        );
        let once_value = binding_type
            .callable_parts()
            .is_some_and(|(_, _, once)| once);
        if !binding.parameters.is_empty()
            || (function_expression(&binding.value) && (!once_value || binding.recursive))
        {
            return Ok(Symbol::Template(Rc::new(Definition {
                module: module.clone(),
                binding: binding.clone(),
                environment: environment.clone(),
                substitutions: substitutions.clone(),
            })));
        }
        if binding_type.callable_parts().is_some()
            && higher_order::has_type_variables(&binding_type)
        {
            let value = self.stage_expression(
                module,
                &binding.value,
                environment,
                substitutions,
                statements,
            )?;
            return Ok(self.move_staged(value, statements));
        }
        let ty = substitute(
            &self.checked.modules[module].binding_types[&binding.span],
            substitutions,
        );
        let native = self.native(module, binding.span, &ty)?;
        let value = self.expression(module, &binding.value, environment, substitutions)?;
        let variable = self.fresh();
        if ty.callable_parts().is_some() && higher_order::has_variables(&ty) {
            // Rust infers the regions of a runtime callable from its
            // construction; an explicit trait object annotation can turn
            // an inferred input lifetime into a higher-ranked one.
            statements.push_str(&format!("let {variable} = {value};\n"));
        } else {
            statements.push_str(&format!("let {variable}: {native} = {value};\n"));
        }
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
            Symbol::Staged(function) => self.staged_function(function, ty),
            Symbol::Bridge {
                trait_name,
                target,
                arguments,
                method,
            } => self.bridge_closure(module, span, trait_name, target, arguments, method, ty, &[]),
            Symbol::TraitCaptures(_) => Err(self.error(
                module,
                span,
                "internal trait capture cannot be used as a value",
            )),
            Symbol::Value { name, .. } => Ok(self.value_place(name)),
            Symbol::Recursive(function) => {
                if &function.ty != ty {
                    return Err(self.error(
                        module,
                        span,
                        "recursive calls must use the same concrete specialization",
                    ));
                }
                Ok(function.construct(self))
            }
            Symbol::Constructor(name, variant) => {
                let index = self.type_index(name);
                if let Type::Function(argument, _) = ty {
                    let native = self.native(module, span, ty)?;
                    let argument = self.native(module, span, argument)?;
                    if name == crate::stdlib::RESULT_TYPE {
                        let variant = &self.checked.entry().types[name].constructors[*variant].name;
                        return Ok(format!(
                            "{{ let __constructor: {native} = ::std::boxed::Box::new(::core::result::Result::{variant}); __constructor }}"
                        ));
                    }
                    if name == crate::stdlib::IO_TYPE {
                        return Ok(format!(
                            "{{ let __constructor: {native} = ::std::boxed::Box::new(__arem::IO); __constructor }}"
                        ));
                    }
                    let recursive = self.checked.entry().types[name].constructors[*variant]
                        .payload
                        .as_ref()
                        .is_some_and(|ty| crate::infer::recursive_edge(ty, name));
                    let payload = if recursive {
                        "::alloc::boxed::Box::new(__payload)"
                    } else {
                        "__payload"
                    };
                    Ok(format!(
                        "{{ let __constructor: {native} = ::std::boxed::Box::new(|__payload: {argument}| __AremType{index}::V{variant} {{ __payload: {payload}, __marker: ::std::marker::PhantomData }}); __constructor }}"
                    ))
                } else {
                    Ok(format!(
                        "__AremType{index}::V{variant} {{ __marker: ::std::marker::PhantomData }}"
                    ))
                }
            }
            Symbol::Foreign(definition) => self.foreign_closure(definition, ty, &[]),
            Symbol::Template(definition) => {
                if !definition.binding.outlives.is_empty() {
                    return Err(self.bounded_application_error(module, span));
                }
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
                if let Some(arguments) =
                    self.checked.modules[module].monad_call_arguments.get(&span)
                {
                    substitutions.extend(
                        arguments
                            .iter()
                            .map(|(id, argument)| (*id, argument.clone())),
                    );
                }
                loop {
                    let before = substitutions.clone();
                    let normalized = crate::infer::normalize_type(
                        &substitute(&template, &substitutions),
                        &self.checked.entry().traits,
                        &self.checked.entry().trait_instances,
                    )
                    .map_err(|message| self.error(module, span, message))?;
                    specialize(&normalized, ty, &mut substitutions);
                    if before == substitutions {
                        break;
                    }
                }
                self.depth += 1;
                let saved_aliases = self.value_aliases.clone();
                let mut captures = Vec::new();
                if !ty.callable_parts().is_some_and(|(_, _, once)| once)
                    && !definition.binding.recursive
                {
                    let mut values = BTreeMap::new();
                    collect_captures(
                        self,
                        &capture_environment(definition),
                        &mut values,
                        &mut BTreeSet::new(),
                    );
                    for (name, capture_type) in &values {
                        let alias = self.fresh();
                        if Self::native_copy(capture_type) {
                            captures.push((
                                alias.clone(),
                                format!("let {alias} = {};", self.value_place(name)),
                            ));
                            self.value_aliases.insert(name.clone(), alias);
                        } else {
                            captures.push((
                                alias.clone(),
                                format!("let {alias} = &({});", self.value_place(name)),
                            ));
                            self.value_aliases
                                .insert(name.clone(), format!("(*{alias})"));
                        }
                    }
                }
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
                self.value_aliases = saved_aliases;
                result.map(|code| {
                    let names = code
                        .split(|character: char| !character.is_alphanumeric() && character != '_')
                        .collect::<BTreeSet<_>>();
                    let captures = captures
                        .into_iter()
                        .filter(|(alias, _)| names.contains(alias.as_str()))
                        .map(|(_, declaration)| declaration)
                        .collect::<String>();
                    format!("{{ {captures} {code} }}")
                })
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
        let Some((argument, result, _)) = ty.callable_parts() else {
            unreachable!()
        };
        let parameter = self.fresh();
        // A template's definition-site dependencies are borrowed even when the
        // caller is consuming. Moving a caller must not move an imported or
        // enclosing helper's private captured values into that caller.
        let saved_aliases = self.value_aliases.clone();
        let used = referenced_names(body);
        let templates = environment
            .iter()
            .filter(|(name, symbol)| {
                (used.contains(*name) || name.starts_with("@trait_"))
                    && matches!(symbol, Symbol::Template(_) | Symbol::TraitCaptures(_))
            })
            .map(|(name, symbol)| (name.clone(), symbol.clone()))
            .collect();
        let mut dependencies = BTreeMap::new();
        collect_captures(self, &templates, &mut dependencies, &mut BTreeSet::new());
        let mut captures = Vec::new();
        for (name, ty) in dependencies {
            let alias = self.fresh();
            let copy = Self::native_copy(&ty);
            captures.push((
                alias.clone(),
                format!(
                    "let {alias} = {}({});",
                    if copy { "" } else { "&" },
                    self.value_place(&name)
                ),
            ));
            self.value_aliases
                .insert(name, if copy { alias } else { format!("(*{alias})") });
        }
        let mut local = environment.clone();
        if parameters[0].name != "_" {
            local.insert(
                parameters[0].name.clone(),
                Symbol::Value {
                    name: parameter.clone(),
                    ty: argument.clone(),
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
        let native = self.native(module, body.span, ty)?;
        let argument = self.native(module, parameters[0].span, argument)?;
        self.value_aliases = saved_aliases;
        let names = code
            .split(|character: char| !character.is_alphanumeric() && character != '_')
            .collect::<BTreeSet<_>>();
        let captures = captures
            .into_iter()
            .filter(|(alias, _)| names.contains(alias.as_str()))
            .map(|(_, declaration)| declaration)
            .collect::<String>();
        Ok(format!(
            "{{ {captures} let __closure: {native} = ::std::boxed::Box::new(move |{parameter}: {argument}| {{ {code} }}); __closure }}"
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
            ExprKind::Tuple(elements) => Ok(format!(
                "({})",
                elements
                    .iter()
                    .map(|element| self.expression(module, element, environment, substitutions))
                    .collect::<Result<Vec<_>, _>>()?
                    .join(", ")
            )),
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
            ExprKind::Record { base, fields } => self.record_expression(
                module,
                expression,
                base.as_deref(),
                fields,
                environment,
                substitutions,
            ),
            ExprKind::Field { value, name } => {
                if (self.checked.modules[module]
                    .trait_methods
                    .contains_key(&expression.span)
                    || self.checked.modules[module]
                        .generic_trait_methods
                        .contains_key(&expression.span))
                    && let Some(path) = expression.value_path()
                {
                    return self.expression(
                        module,
                        &Expr {
                            kind: ExprKind::Name(path),
                            span: expression.span,
                        },
                        environment,
                        substitutions,
                    );
                }
                if let Some(path) = expression.value_path()
                    && let Some(symbol) = environment.get(&path.join("."))
                {
                    let ty = self.ty(module, expression.span, substitutions);
                    return self.symbol(module, expression.span, symbol, &ty);
                }
                let mut ty = self.ty(module, value.span, substitutions);
                let borrowed = matches!(&ty, Type::Named { name, .. } if name == "@ref");
                while let Type::Named { name, arguments } = &ty {
                    if name != "@ref" {
                        break;
                    }
                    ty = arguments[0].clone();
                }
                let Type::Named { name: nominal, .. } = ty else {
                    unreachable!("checked record field")
                };
                let field = self.checked.entry().types[&nominal]
                    .fields
                    .as_ref()
                    .unwrap()
                    .iter()
                    .position(|field| field.name == *name)
                    .unwrap();
                let recursive = crate::infer::recursive_edge(
                    &self.checked.entry().types[&nominal]
                        .fields
                        .as_ref()
                        .unwrap()[field]
                        .ty,
                    &nominal,
                );
                let value = self.expression(module, value, environment, substitutions)?;
                Ok(format!(
                    "{}{}({value}).__field{field}",
                    if borrowed { "&" } else { "" },
                    if recursive { "*" } else { "" }
                ))
            }
            ExprKind::Name(path) => {
                let ty = self.ty(module, span, substitutions);
                if let Some(method) = self.checked.modules[module]
                    .generic_trait_methods
                    .get(&span)
                {
                    let self_type = crate::infer::normalize_type(
                        &substitute(&method.self_type, substitutions),
                        &self.checked.entry().traits,
                        &self.checked.entry().trait_instances,
                    )
                    .map_err(|message| self.error(module, span, message))?;
                    let Type::Named {
                        name: target,
                        arguments,
                    } = &self_type
                    else {
                        return Err(self.error(
                            module,
                            span,
                            format!("trait specialization needs concrete Self, found {self_type}"),
                        ));
                    };
                    let trait_arguments = method
                        .arguments
                        .iter()
                        .map(|ty| {
                            crate::infer::normalize_type(
                                &substitute(ty, substitutions),
                                &self.checked.entry().traits,
                                &self.checked.entry().trait_instances,
                            )
                        })
                        .collect::<Result<Vec<_>, _>>()
                        .map_err(|message| self.error(module, span, message))?;
                    let instance = self
                        .checked
                        .entry()
                        .trait_instances
                        .get(&(method.trait_name.clone(), target.clone(), trait_arguments))
                        .filter(|_| {
                            crate::infer::supported_trait_target(&method.trait_name, arguments)
                        })
                        .ok_or_else(|| {
                            self.error(
                                module,
                                span,
                                format!(
                                    "no executable implementation of {} for {self_type}",
                                    method.trait_name
                                ),
                            )
                        })?;
                    if instance.foreign {
                        return self.symbol(
                            module,
                            span,
                            &Symbol::Bridge {
                                trait_name: method.trait_name.clone(),
                                target: target.clone(),
                                arguments: method
                                    .arguments
                                    .iter()
                                    .map(|ty| {
                                        crate::infer::normalize_type(
                                            &substitute(ty, substitutions),
                                            &self.checked.entry().traits,
                                            &self.checked.entry().trait_instances,
                                        )
                                    })
                                    .collect::<Result<_, _>>()
                                    .map_err(|message| self.error(module, span, message))?,
                                method: method.method.clone(),
                            },
                            &ty,
                        );
                    }
                    let reference = &instance.methods[&method.method];
                    let symbol = self.methods.get(reference).cloned().ok_or_else(|| {
                        self.error(
                            module,
                            span,
                            "trait implementation is not initialized before this use",
                        )
                    })?;
                    self.symbol(module, span, &symbol, &ty)
                } else if let Some(method) = self.checked.modules[module].trait_methods.get(&span) {
                    let symbol = self.methods[method].clone();
                    self.symbol(module, span, &symbol, &ty)
                } else {
                    self.symbol(module, span, &environment[&path.join(".")], &ty)
                }
            }
            ExprKind::Apply { function, argument } => {
                if let Some(call) =
                    self.bounded_application(module, expression, environment, substitutions)?
                {
                    return Ok(call);
                }
                // Declare an owned temporary before the callable, but evaluate
                // it afterwards. Typed callable lifetimes may mention their
                // argument, so the referent must outlive the callable's drop.
                // Named/field places must remain borrows, never hidden moves.
                let borrowed_temporary = match &argument.kind {
                    ExprKind::Unary { operator, operand }
                        if operator == "&"
                            && matches!(
                                operand.kind,
                                ExprKind::Apply { .. }
                                    | ExprKind::Record { .. }
                                    | ExprKind::Tuple(_)
                                    | ExprKind::If { .. }
                                    | ExprKind::Let { .. }
                                    | ExprKind::Match { .. }
                            ) =>
                    {
                        Some(operand.as_ref())
                    }
                    _ => None,
                };
                let reusable = matches!(
                    self.ty(module, function.span, substitutions),
                    Type::Function(..)
                );
                let function = self.expression(module, function, environment, substitutions)?;
                // Calling Fn borrows its place, including record fields and
                // explicitly dereferenced shared callable references. FnOnce
                // still consumes its value.
                let function = if reusable {
                    format!("&({function})")
                } else {
                    function
                };
                let temporary = self.fresh();
                if let Some(operand) = borrowed_temporary {
                    let owner = self.fresh();
                    let value = self.expression(module, operand, environment, substitutions)?;
                    return Ok(format!(
                        "{{ let {owner}; let {temporary} = {function}; {owner} = {value}; {temporary}(&{owner}) }}"
                    ));
                }
                let argument = self.expression(module, argument, environment, substitutions)?;
                Ok(format!(
                    "{{ let {temporary} = {function}; {temporary}({argument}) }}"
                ))
            }
            ExprKind::Function {
                parameters, body, ..
            } => {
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
                let Type::Named { name, arguments } = &action_ty else {
                    return Err(self.error(
                        module,
                        span,
                        "let* specialization requires a concrete action type",
                    ));
                };
                let method =
                    match &self.checked.modules[module].bind_methods[&span] {
                        crate::infer::BindTarget::Concrete(method) => method,
                        crate::infer::BindTarget::Generic => {
                            let key = ("Core.Monad.Monad".into(), name.clone(), vec![]);
                            let instance =
                                self.checked.entry().trait_instances.get(&key).ok_or_else(
                                    || {
                                        self.error(
                                            module,
                                            span,
                                            format!(
                                                "no executable Monad implementation for {action_ty}"
                                            ),
                                        )
                                    },
                                )?;
                            &instance.methods["bind"]
                        }
                    };
                let continuation_ty = Type::once(
                    arguments[0].clone(),
                    self.ty(module, body.span, substitutions),
                );
                let bind_ty = Type::Function(
                    Box::new(action_ty),
                    Box::new(Type::once(
                        continuation_ty.clone(),
                        self.ty(module, body.span, substitutions),
                    )),
                );
                let symbol = self.methods.get(method).cloned().ok_or_else(|| {
                    self.error(
                        module,
                        span,
                        "Monad implementation is not initialized before this use",
                    )
                })?;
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
                    "{{ let {function} = {bind}; let {partial} = {function}({action}); {partial}({continuation}) }}"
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
                } else if operator == "&" {
                    Ok(format!("&({operand})"))
                } else if operator == "*" {
                    Ok(format!("*({operand})"))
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

// Conservatively retain names mentioned by a definition, rather than every
// earlier value in its scope. Nested shadowing may retain extra candidates;
// emitted template aliases are further narrowed using the generated body.
fn referenced_names(expression: &Expr) -> BTreeSet<String> {
    fn names(expression: &Expr, result: &mut BTreeSet<String>) {
        match &expression.kind {
            ExprKind::Tuple(elements) => {
                for element in elements {
                    names(element, result);
                }
            }
            ExprKind::Record { base, fields } => {
                if let Some(base) = base {
                    names(base, result);
                }
                for field in fields {
                    names(&field.value, result);
                }
            }
            ExprKind::Field { value, .. } => {
                if let Some(path) = expression.value_path() {
                    result.insert(path.join("."));
                }
                names(value, result);
            }
            ExprKind::Name(path) => {
                result.insert(path.join("."));
            }
            ExprKind::Apply { function, argument } => {
                names(function, result);
                names(argument, result);
            }
            ExprKind::Function { body, .. } => names(body, result),
            ExprKind::Let { binding, body } => {
                names(&binding.value, result);
                names(body, result);
            }
            ExprKind::LetBind { action, body, .. } => {
                names(action, result);
                names(body, result);
            }
            ExprKind::Match { value, arms } => {
                names(value, result);
                for arm in arms {
                    if let Some(guard) = &arm.guard {
                        names(guard, result);
                    }
                    names(&arm.body, result);
                }
            }
            ExprKind::If {
                condition,
                then_branch,
                else_branch,
            } => {
                names(condition, result);
                names(then_branch, result);
                names(else_branch, result);
            }
            ExprKind::Unary { operand, .. } => names(operand, result),
            ExprKind::Binary { left, right, .. } => {
                names(left, result);
                names(right, result);
            }
            ExprKind::Annotated { expression, .. } => names(expression, result),
            _ => {}
        }
    }
    let mut used = BTreeSet::new();
    names(expression, &mut used);
    used
}

fn capture_environment(definition: &Definition) -> Environment {
    let mut used = referenced_names(&definition.binding.value);
    for parameter in &definition.binding.parameters {
        used.remove(&parameter.name);
    }
    definition
        .environment
        .iter()
        .filter(|(name, symbol)| {
            used.contains(*name)
                || name.starts_with("@trait_method:")
                || matches!(symbol, Symbol::TraitCaptures(_))
        })
        .map(|(name, symbol)| (name.clone(), symbol.clone()))
        .collect()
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
                collect_captures(generator, &capture_environment(definition), values, visited);
            }
            Symbol::Staged(function) if visited.insert(Rc::as_ptr(function) as usize) => {
                values.extend(function.borrowed_captures.clone());
                if let Some(token) = &function.token {
                    values.insert(
                        token.clone(),
                        Type::Named {
                            name: "@native:__AremOnce".into(),
                            arguments: vec![],
                        },
                    );
                }
                collect_captures(generator, &function.environment, values, visited);
            }
            Symbol::TraitCaptures(trait_name) => {
                for ((name, _, _), instance) in &generator.checked.entry().trait_instances {
                    if name == trait_name {
                        for method in instance.methods.values() {
                            if let Some(symbol) = generator.methods.get(method) {
                                collect_captures(
                                    generator,
                                    &BTreeMap::from([("@method".into(), symbol.clone())]),
                                    values,
                                    visited,
                                );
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
