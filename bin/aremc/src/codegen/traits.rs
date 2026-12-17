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

type NativeTrait = (String, bool, BTreeSet<String>, BTreeSet<Function>);

pub(super) fn native_trait(
    checked: &CheckedProject,
    records: &BTreeMap<String, records::Record<'_>>,
    name: &str,
    method_functions: &BTreeMap<crate::infer::MethodRef, Function>,
    no_std: bool,
) -> Result<NativeTrait, ProjectError> {
    let definition = &checked.entry().traits[name];
    let mut generator = Generator {
        checked,
        module: checked.entry(),
        method_functions,
        used_traits: BTreeSet::new(),
        next_local: 0,
        calls: BTreeSet::new(),
        expression_types: &checked.entry().expression_types,
        unsupported: None,
        no_std,
        uses_alloc: false,
        uses_callable_contracts: false,
        records,
        used_records: BTreeSet::new(),
        checked_patterns: &checked.entry().checked_patterns,
        variables: BTreeMap::new(),
        callables: Vec::new(),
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
    let generated = (|| -> Result<String, Diagnostic> {
        let mut names = BTreeMap::from([(definition.self_name.clone(), "Self".into())]);
        for (local, canonical) in &definition.associated {
            if !checked.entry().types[canonical].parameters.is_empty() {
                return Err(error(
                    span,
                    "trait-constrained library functions with generic associated types require GAT library emission, which is not implemented yet",
                ));
            }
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
        for local in definition.associated.keys() {
            writeln!(output, "type r#{local};").unwrap();
        }
        for (method, signature) in &definition.methods {
            let signature = rename_types(signature, &names);
            let mut free = BTreeSet::new();
            type_variables(&signature, &mut free);
            free.retain(|id| !definition.parameters.contains(id));
            let generics =
                generic_arguments(&free.iter().map(|id| format!("T{id}")).collect::<Vec<_>>());
            generator
                .variables
                .extend(free.iter().map(|id| (*id, format!("T{id}"))));
            let (inputs, result) = native_signature(&mut generator, &signature, span)?;
            writeln!(
                output,
                "fn r#{method}{generics}({}) -> {result};",
                inputs.join(", ")
            )
            .unwrap();
        }
        output.push_str("}\n");
        for ((trait_name, target, arguments), instance) in &checked.entry().trait_instances {
            if trait_name != name {
                continue;
            }
            let generated = (|| -> Result<(), Diagnostic> {
                let span = instance.span;
                let target = generator.native_type(
                    &Type::Named {
                        name: target.clone(),
                        arguments: vec![],
                    },
                    span,
                )?;
                let path = generator.trait_path(name, arguments, span)?;
                writeln!(output, "impl {path} for {target} {{").unwrap();
                for (local, canonical) in &definition.associated {
                    let value = crate::infer::expand_trait_aliases(
                        &instance.aliases[canonical].value,
                        &instance.aliases,
                    )
                    .map_err(|message| error(span, message))?;
                    writeln!(
                        output,
                        "type r#{local} = {};",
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
                    let signature = crate::infer::expand_trait_aliases(
                        &signature.replace(&replacements),
                        &instance.aliases,
                    )
                    .map_err(|message| error(span, message))?;
                    let mut free = BTreeSet::new();
                    type_variables(&signature, &mut free);
                    generator.variables = free.iter().map(|id| (*id, format!("T{id}"))).collect();
                    let generics = generic_arguments(
                        &generator.variables.values().cloned().collect::<Vec<_>>(),
                    );
                    let (inputs, result) = native_signature(&mut generator, &signature, span)?;
                    let arguments = (0..inputs.len())
                        .map(|index| format!("arg{index}"))
                        .collect::<Vec<_>>();
                    let function = method_functions[&instance.methods[method]];
                    if inputs.len() != function.arity {
                        return Err(error(
                            span,
                            "library implementation methods currently require explicit parameters for every argument",
                        ));
                    }
                    generator.calls.insert(function);
                    writeln!(
                        output,
                        "fn r#{method}{generics}({}) -> {result} {{ {}({}) }}",
                        inputs.join(", "),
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

fn native_signature(
    generator: &mut Generator<'_>,
    ty: &Type,
    span: Span,
) -> Result<(Vec<String>, String), Diagnostic> {
    let mut result = ty;
    let mut inputs = Vec::new();
    while let Some((argument, following, _)) = result.callable_parts() {
        inputs.push(format!(
            "arg{}: {}",
            inputs.len(),
            generator.native_type(argument, span)?
        ));
        result = following;
    }
    Ok((inputs, generator.native_type(result, span)?))
}

impl Generator<'_> {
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
        if arguments.len() != arity + 1 {
            return Err(error(
                span,
                "generic associated type library projections are not implemented yet",
            ));
        }
        let target = self.native_type(&arguments[0], span)?;
        let path = self.trait_path(trait_name, &arguments[1..], span)?;
        Ok(format!("<{target} as {path}>::r#{associated}"))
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
        module: checked.entry(),
        method_functions,
        used_traits: BTreeSet::new(),
        next_local: 0,
        calls: BTreeSet::new(),
        expression_types: &checked.entry().expression_types,
        unsupported: None,
        no_std,
        uses_alloc: false,
        uses_callable_contracts: false,
        records,
        used_records: BTreeSet::new(),
        checked_patterns: &checked.entry().checked_patterns,
        variables: BTreeMap::new(),
        callables: Vec::new(),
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
