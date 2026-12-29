//! Native Rust bounds and pure foreign-trait calls. Explicit implementation
//! evidence is always compiled, even if no exported function uses it.
use super::*;
use crate::infer::GenericTraitMethod;

pub(super) fn trait_identifier(checked: &CheckedProject, name: &str) -> String {
    format!(
        "__arem_trait_{}",
        checked
            .entry()
            .traits
            .keys()
            .position(|key| key == name)
            .unwrap()
    )
}

type NativeTrait = (
    String,
    bool,
    BTreeSet<String>,
    BTreeSet<Function>,
    BTreeSet<String>,
    io::Support,
);

pub(super) struct InstanceMethods<'a> {
    pub(super) captures: &'a Captures,
    pub(super) definitions: &'a BTreeMap<Function, Definition<'a>>,
    pub(super) methods: &'a BTreeSet<String>,
    pub(super) instance_functions: &'a BTreeSet<Function>,
}

pub(super) fn native_trait(
    checked: &CheckedProject,
    records: &BTreeMap<String, records::Record<'_>>,
    name: &str,
    method_functions: &BTreeMap<crate::infer::MethodRef, Function>,
    no_std: bool,
    state: Option<InstanceMethods<'_>>,
) -> Result<NativeTrait, ProjectError> {
    let definition = &checked.entry().traits[name];
    let mut generator = Generator {
        checked,
        definitions: &BTreeMap::new(),
        expanding_partials: Vec::new(),
        partial_error: None,
        module: checked.entry(),
        method_functions,
        used_traits: BTreeSet::new(),
        next_local: 0,
        calls: BTreeSet::new(),
        trait_calls: BTreeSet::new(),
        initialized: BTreeSet::new(),
        initializing: false,
        captures: &BTreeMap::new(),
        instance_dispatch: None,
        expression_types: &checked.entry().expression_types,
        unsupported: None,
        no_std,
        uses_alloc: false,
        uses_callable_contracts: false,
        uses_callable_stages: false,
        uses_callable_selection: false,
        io_support: io::Support::default(),
        uses_hosted_io: false,
        records,
        used_records: BTreeSet::new(),
        checked_patterns: &checked.entry().checked_patterns,
        variables: BTreeMap::new(),
        predicates: Vec::new(),
        callables: Vec::new(),
        async_definitions: BTreeMap::new(),
    };
    let identifier = trait_identifier(checked, name);
    let source = checked.project.order.iter().find_map(|path| {
        let module_name = path
            .strip_prefix(&checked.project.source_root)
            .unwrap_or(path)
            .with_extension("")
            .to_string_lossy()
            .replace('/', ".");
        checked.project.modules[path]
            .syntax
            .items
            .iter()
            .find_map(|item| {
                if let Item::Trait(declaration) = item
                    && format!("{module_name}.{}", declaration.name) == name
                {
                    Some((&checked.project.modules[path], declaration.span))
                } else {
                    None
                }
            })
    });
    let (source, span) = source.unwrap_or((
        &checked.project.modules[&checked.project.entry],
        Span { start: 0, end: 0 },
    ));
    let mut diagnostic_source = source;
    let is_stateful = |method: &str| {
        state
            .as_ref()
            .is_some_and(|state| state.methods.contains(method))
    };
    let generated = (|| -> Result<String, Diagnostic> {
        let mut names = BTreeMap::from([(definition.self_name.clone(), "Self".into())]);
        for (local, canonical) in &definition.associated {
            names.insert(canonical.clone(), format!("Self::r#{local}"));
        }
        generator.variables = definition
            .parameters
            .iter()
            .enumerate()
            .map(|(index, id)| (*id, format!("P{index}")))
            .collect();
        let parameters =
            generic_arguments(&generator.variables.values().cloned().collect::<Vec<_>>());
        let mut output = format!("pub trait {identifier}{parameters}: Sized {{\n");
        for (local, canonical) in &definition.associated {
            let generics =
                type_parameters(checked.entry().types[canonical].parameters.iter().copied());
            writeln!(output, "type r#{local}{generics};").unwrap();
        }
        for (method, signature) in &definition.methods {
            let signature = rename_types(signature, &names);
            let mut free = BTreeSet::new();
            type_variables(&signature, &mut free);
            free.retain(|id| !definition.parameters.contains(id));
            let (signature, _) = native_method(
                &mut generator,
                method,
                &signature,
                &free,
                is_stateful(method),
                span,
            )?;
            writeln!(output, "{signature};").unwrap();
        }
        output.push_str("}\n");
        let instances = checked
            .entry()
            .trait_instances
            .iter()
            // Core.IO has a different concrete thunk type for each action.
            .filter(|((trait_name, _, _), instance)| {
                trait_name == name && instance.module != std::path::Path::new("Core/IO.arem")
            });
        for ((_, _, arguments), instance) in instances {
            let generated = (|| -> Result<(), Diagnostic> {
                let span = instance.span;
                let target = &instance.aliases[&definition.self_name].value;
                let mut parameters = BTreeSet::new();
                type_variables(target, &mut parameters);
                let scope: BTreeMap<_, _> = parameters
                    .iter()
                    .map(|id| (*id, format!("T{id}")))
                    .collect();
                generator.variables = scope.clone();
                let generics = type_parameters(parameters);
                let target = generator.native_type(target, span)?;
                let path = generator.trait_path(name, arguments, span)?;
                writeln!(output, "impl{generics} {path} for {target} {{").unwrap();
                for (local, canonical) in &definition.associated {
                    let alias = &instance.aliases[canonical];
                    let value = crate::infer::expand_trait_aliases(&alias.value, &instance.aliases)
                        .map_err(|message| error(span, message))?;
                    generator.variables = scope.clone();
                    generator
                        .variables
                        .extend(alias.parameters.iter().map(|id| (*id, format!("T{id}"))));
                    let generics = type_parameters(alias.parameters.iter().copied());
                    writeln!(
                        output,
                        "type r#{local}{generics} = {};",
                        generator.native_type(&value, span)?
                    )
                    .unwrap();
                }
                let replacements = definition
                    .parameters
                    .iter()
                    .copied()
                    .zip(arguments.iter().cloned())
                    .collect();
                for (method, signature) in &definition.methods {
                    let signature = signature.replace(&replacements);
                    let mut free = BTreeSet::new();
                    // A GAT alias can ignore a parameter. Keep the method's
                    // generic arity even when an implementation erases it.
                    type_variables(&signature, &mut free);
                    let signature =
                        crate::infer::expand_trait_aliases(&signature, &instance.aliases)
                            .map_err(|message| error(span, message))?;
                    generator.variables = scope.clone();
                    let (signature, arity) = native_method(
                        &mut generator,
                        method,
                        &signature,
                        &free,
                        is_stateful(method),
                        span,
                    )?;
                    let function = method_functions[&instance.methods[method]];
                    if arity != function.arity {
                        return Err(error(
                            span,
                            "library implementation methods currently require explicit parameters for every argument",
                        ));
                    }
                    let mut arguments = Vec::new();
                    if let Some(state) = &state
                        && state.instance_functions.contains(&function)
                    {
                        arguments.push("__arem_instance".into());
                    } else if let Some(state) = &state {
                        for slot in state.captures.get(&function).into_iter().flatten() {
                            let borrow = if owned_initialized_value(state.definitions[slot].ty) {
                                "&"
                            } else {
                                ""
                            };
                            arguments.push(format!(
                                "{borrow}__arem_instance.{}",
                                initialized_slot(*slot)
                            ));
                        }
                    }
                    arguments.extend((0..arity).map(|index| format!("arg{index}")));
                    generator.calls.insert(function);
                    writeln!(
                        output,
                        "{signature} {{ {}({}) }}",
                        function.path(),
                        arguments.join(", ")
                    )
                    .unwrap();
                }
                output.push_str("}\n");
                Ok(())
            })();
            // Preserve the implementation's source location, not the trait's.
            if let Err(diagnostic) = generated {
                diagnostic_source = &checked.project.modules[&instance.module];
                return Err(diagnostic);
            }
        }
        Ok(output)
    })();
    let output = generated.map_err(|diagnostic| diagnostic_source.error(diagnostic))?;
    Ok((
        output,
        generator.uses_alloc,
        generator.used_records,
        generator.calls,
        generator.used_traits,
        generator.io_support,
    ))
}

fn rename_types(ty: &Type, names: &BTreeMap<String, String>) -> Type {
    match ty {
        Type::Named { name, arguments } => Type::Named {
            name: names
                .get(name)
                .map_or_else(|| name.clone(), |name| format!("@rust:{name}")),
            arguments: arguments.iter().map(|ty| rename_types(ty, names)).collect(),
        },
        Type::Function(a, b) => Type::Function(
            Box::new(rename_types(a, names)),
            Box::new(rename_types(b, names)),
        ),
        other => other.clone(),
    }
}

fn type_parameters(ids: impl IntoIterator<Item = u32>) -> String {
    generic_arguments(
        &ids.into_iter()
            .map(|id| format!("T{id}"))
            .collect::<Vec<_>>(),
    )
}

fn native_method(
    generator: &mut Generator<'_>,
    name: &str,
    ty: &Type,
    variables: &BTreeSet<u32>,
    stateful: bool,
    span: Span,
) -> Result<(String, usize), Diagnostic> {
    generator.callables.clear();
    generator
        .variables
        .extend(variables.iter().map(|id| (*id, format!("T{id}"))));
    let mut result = ty;
    let mut inputs = Vec::new();
    while let Some((argument, following, _)) = result.callable_parts() {
        inputs.push(format!(
            "arg{}: {}",
            inputs.len(),
            generator.parameter_type(argument, span)?
        ));
        result = following;
    }
    let result = generator.native_type(result, span)?;
    let generics = generic_arguments(
        &variables
            .iter()
            .map(|id| format!("T{id}"))
            .chain(generator.callables.iter().map(|(name, _)| name.clone()))
            .collect::<Vec<_>>(),
    );
    let bounds = generator
        .callables
        .iter()
        .map(|(_, bound)| bound.as_str())
        .collect::<Vec<_>>();
    let bounds = if bounds.is_empty() {
        String::new()
    } else {
        format!(" where {}", bounds.join(", "))
    };
    let arity = inputs.len();
    if stateful {
        inputs.insert(
            0,
            "__arem_instance: &super::__arem_initialization::Instance".into(),
        );
    }
    Ok((
        format!(
            "fn r#{name}{generics}({}) -> {result}{bounds}",
            inputs.join(", ")
        ),
        arity,
    ))
}

impl Generator<'_> {
    pub(super) fn trait_bound_path(
        &mut self,
        predicate: &crate::infer::Predicate,
        span: Span,
    ) -> Result<String, Diagnostic> {
        let path = self.trait_path(&predicate.trait_name, &[], span)?;
        let mut arguments = predicate
            .arguments
            .iter()
            .map(|ty| self.native_type(ty, span))
            .collect::<Result<Vec<_>, _>>()?;
        for (name, ty) in &predicate.associated {
            let ty = self.native_type(ty, span)?;
            arguments.push(format!("r#{name} = {ty}"));
        }
        Ok(format!("{path}{}", generic_arguments(&arguments)))
    }

    pub(super) fn trait_path(
        &mut self,
        name: &str,
        arguments: &[Type],
        span: Span,
    ) -> Result<String, Diagnostic> {
        let definition = &self.checked.entry().traits[name];
        let path = if let Some(path) = &definition.rust {
            format!("::{path}")
        } else {
            self.used_traits.insert(name.into());
            format!(
                "super::__arem_traits::{}",
                trait_identifier(self.checked, name)
            )
        };
        let arguments = arguments
            .iter()
            .map(|ty| self.native_type(ty, span))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(format!("{path}{}", generic_arguments(&arguments)))
    }

    pub(super) fn projection_type(
        &mut self,
        name: &str,
        arguments: &[Type],
        span: Span,
    ) -> Result<String, Diagnostic> {
        let (trait_name, associated) = name
            .strip_prefix("@projection:")
            .unwrap()
            .rsplit_once("::")
            .unwrap();
        let arity = self.checked.entry().traits[trait_name].parameters.len();
        let target = self.native_type(&arguments[0], span)?;
        let (trait_arguments, associated_arguments) = arguments[1..].split_at(arity);
        let path = self.trait_path(trait_name, trait_arguments, span)?;
        let associated_arguments = associated_arguments
            .iter()
            .map(|ty| self.native_type(ty, span))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(format!(
            "<{target} as {path}>::r#{associated}{}",
            generic_arguments(&associated_arguments)
        ))
    }

    pub(super) fn trait_application(
        &mut self,
        callee: &Expr,
        arguments: &[&Expr],
        method: &GenericTraitMethod,
        environment: &Environment,
    ) -> Result<String, Diagnostic> {
        let span = callee.span;
        let target = self.native_type(&method.self_type, span)?;
        let path = self.trait_path(&method.trait_name, &method.arguments, span)?;
        let definition = &self.checked.entry().traits[&method.trait_name];
        let instance = if definition.rust.is_none() {
            self.trait_instance_argument(&method.trait_name, &method.method)
        } else {
            None
        };
        let mapping = definition.rust_methods.get(&method.method).cloned();
        let mut result = &self.expression_types[&span];
        let mut arity = 0;
        while let Some((_, following, _)) = result.callable_parts() {
            arity += 1;
            result = following;
        }
        if arity != arguments.len() {
            return Err(error(
                span,
                "Rust trait calls must be fully applied in Rust libraries",
            ));
        }
        let result = self.native_type(result, span)?;
        // Keep the explicit Unit argument's evaluation even for nullary Rust methods.
        let mut statements = String::new();
        let mut inputs = Vec::new();
        for argument in arguments {
            let value = self.expression(argument, environment)?;
            let name = self.local();
            statements.push_str(&format!("let {name} = {value}; "));
            inputs.push(name);
        }
        if mapping.as_ref().is_some_and(|mapping| mapping.nullary) {
            inputs.clear();
        }
        if let Some(instance) = instance {
            inputs.insert(0, instance.into());
        }
        let method_name = mapping
            .as_ref()
            .map_or(method.method.as_str(), |mapping| &mapping.name);
        Ok(format!(
            "{{ {statements}let __result: {result} = <{target} as {path}>::r#{method_name}({}); __result }}",
            inputs.join(", ")
        ))
    }
}

pub(super) fn evidence(
    checked: &CheckedProject,
    records: &BTreeMap<String, records::Record<'_>>,
    method_functions: &BTreeMap<crate::infer::MethodRef, Function>,
    no_std: bool,
) -> Result<(String, bool, BTreeSet<String>), ProjectError> {
    let mut output = String::from("#[allow(dead_code, unused_variables)]\nmod __arem_evidence {\n");
    let mut generator = Generator {
        checked,
        definitions: &BTreeMap::new(),
        expanding_partials: Vec::new(),
        partial_error: None,
        module: checked.entry(),
        method_functions,
        used_traits: BTreeSet::new(),
        next_local: 0,
        calls: BTreeSet::new(),
        trait_calls: BTreeSet::new(),
        initialized: BTreeSet::new(),
        initializing: false,
        captures: &BTreeMap::new(),
        instance_dispatch: None,
        expression_types: &checked.entry().expression_types,
        unsupported: None,
        no_std,
        uses_alloc: false,
        uses_callable_contracts: false,
        uses_callable_stages: false,
        uses_callable_selection: false,
        io_support: io::Support::default(),
        uses_hosted_io: false,
        records,
        used_records: BTreeSet::new(),
        checked_patterns: &checked.entry().checked_patterns,
        variables: BTreeMap::new(),
        predicates: Vec::new(),
        callables: Vec::new(),
        async_definitions: BTreeMap::new(),
    };
    for (index, ((trait_name, target, arguments), instance)) in checked
        .entry()
        .trait_instances
        .iter()
        .filter(|(_, instance)| instance.foreign)
        .enumerate()
    {
        let generated = (|| -> Result<(), Diagnostic> {
            let span = instance.span;
            let target = generator.native_type(
                &Type::Named {
                    name: target.clone(),
                    arguments: vec![],
                },
                span,
            )?;
            let definition = &checked.entry().traits[trait_name];
            let mut bounds = arguments
                .iter()
                .map(|ty| generator.native_type(ty, span))
                .collect::<Result<Vec<_>, _>>()?;
            for (name, canonical) in &definition.associated {
                let ty = crate::infer::expand_trait_aliases(
                    &instance.aliases[canonical].value,
                    &instance.aliases,
                )
                .map_err(|message| error(span, message))?;
                bounds.push(format!("r#{name} = {}", generator.native_type(&ty, span)?));
            }
            let bound = format!(
                "::{}{}",
                definition.rust.as_ref().unwrap(),
                generic_arguments(&bounds)
            );
            writeln!(output, "struct Evidence{index}<T: {bound}>(::core::marker::PhantomData<T>);\nfn check{index}() {{ let _: Evidence{index}<{target}> = Evidence{index}(::core::marker::PhantomData); }}").unwrap();
            let path = generator.trait_path(trait_name, arguments, span)?;
            let replacements = definition
                .parameters
                .iter()
                .copied()
                .zip(arguments.iter().cloned())
                .collect();
            for (method_index, (name, mapping)) in definition.rust_methods.iter().enumerate() {
                let signature = crate::infer::expand_trait_aliases(
                    &definition.methods[name].replace(&replacements),
                    &instance.aliases,
                )
                .map_err(|message| error(span, message))?;
                let mut variables = BTreeSet::new();
                type_variables(&signature, &mut variables);
                generator.variables = variables
                    .into_iter()
                    .map(|id| (id, format!("T{id}")))
                    .collect();
                let generic =
                    generic_arguments(&generator.variables.values().cloned().collect::<Vec<_>>());
                let mut result = &signature;
                let mut parameters = Vec::new();
                let mut inputs = Vec::new();
                while let Some((argument, following, _)) = result.callable_parts() {
                    let name = format!("arg{}", inputs.len());
                    parameters.push(format!(
                        "{name}: {}",
                        generator.native_type(argument, span)?
                    ));
                    inputs.push(name);
                    result = following;
                }
                if mapping.nullary {
                    inputs.clear();
                }
                let result = generator.native_type(result, span)?;
                writeln!(output, "fn method{index}_{method_index}{generic}({}) -> {result} {{ <{target} as {path}>::r#{}({}) }}", parameters.join(", "), mapping.name, inputs.join(", ")).unwrap();
            }
            Ok(())
        })();
        generated
            .map_err(|diagnostic| checked.project.modules[&instance.module].error(diagnostic))?;
    }
    output.push_str("}\n\n");
    Ok((output, generator.uses_alloc, generator.used_records))
}
