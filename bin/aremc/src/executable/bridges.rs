//! Pure foreign-trait adapters. Rust validates the evidence and method signatures;
//! the explicit pure declaration, not a Rust trait name, supplies the purity promise.

use super::*;

impl Generator<'_> {
    fn bridge_index(&self, trait_name: &str, target: &str, arguments: &[Type]) -> usize {
        self.checked
            .entry()
            .trait_instances
            .iter()
            .filter(|(_, instance)| instance.foreign)
            .position(|((name, self_name, args), _)| {
                name == trait_name && self_name == target && args == arguments
            })
            .expect("checked foreign implementation")
    }

    fn bridge_method_index(&self, trait_name: &str, method: &str) -> usize {
        self.checked.entry().traits[trait_name]
            .methods
            .keys()
            .position(|name| name == method)
            .expect("checked bridge method")
    }

    fn bridge_signature(
        &self,
        trait_name: &str,
        target: &str,
        arguments: &[Type],
        method: &str,
    ) -> Result<Type, String> {
        let definition = &self.checked.entry().traits[trait_name];
        let instance = &self.checked.entry().trait_instances
            [&(trait_name.into(), target.into(), arguments.to_vec())];
        let substitutions = definition
            .parameters
            .iter()
            .copied()
            .zip(arguments.iter().cloned())
            .collect();
        crate::infer::expand_trait_aliases(
            &substitute(&definition.methods[method], &substitutions),
            &instance.aliases,
        )
    }

    pub(super) fn bridge_definitions(&mut self) -> Result<String, ProjectError> {
        let saved_lifetime = std::mem::replace(&mut self.lifetime, "'env".into());
        let saved_names = std::mem::take(&mut self.named_lifetimes);
        let entries = self
            .checked
            .entry()
            .trait_instances
            .iter()
            .filter(|(_, instance)| instance.foreign)
            .map(|(key, instance)| (key.clone(), instance.clone()))
            .collect::<Vec<_>>();
        let mut output = String::new();
        for (index, ((trait_name, target, arguments), instance)) in entries.into_iter().enumerate()
        {
            let definition = self.checked.entry().traits[&trait_name].clone();
            let path = definition.rust.as_ref().expect("foreign trait path");
            let used_methods = definition
                .rust_methods
                .keys()
                .filter(|method| {
                    self.used_bridges.contains(&(
                        trait_name.clone(),
                        target.clone(),
                        arguments.clone(),
                        (*method).clone(),
                    ))
                })
                .cloned()
                .collect::<BTreeSet<_>>();
            // Validate source declarations even when unused. Bundled Std is
            // validated by its own build; consumers need only live adapters.
            if used_methods.is_empty()
                && crate::stdlib::by_path(&instance.module)
                    .is_some_and(|module| module.name[0] == "Std")
            {
                continue;
            }
            let mut rust_args = arguments
                .iter()
                .map(|ty| self.native(&instance.module, instance.span, ty))
                .collect::<Result<Vec<_>, _>>()?;
            for (local, canonical) in &definition.associated {
                let alias = &instance.aliases[canonical];
                let value = crate::infer::expand_trait_aliases(&alias.value, &instance.aliases)
                    .map_err(|message| self.error(&instance.module, instance.span, message))?;
                rust_args.push(format!(
                    "{local} = {}",
                    self.native(&instance.module, instance.span, &value)?
                ));
            }
            let trait_bound = format!(
                "::{path}{}",
                if rust_args.is_empty() {
                    String::new()
                } else {
                    format!("<{}>", rust_args.join(", "))
                }
            );
            let target_type = self.native(
                &instance.module,
                instance.span,
                &Type::Named {
                    name: target.clone(),
                    arguments: Vec::new(),
                },
            )?;
            output.push_str(&format!("#[allow(dead_code)] struct __AremEvidence{index}<'env, T: {trait_bound}>(::std::marker::PhantomData<(&'env (), T)>);\n#[allow(dead_code)] fn __arem_check_bridge_{index}<'env>() {{ let _: __AremEvidence{index}<'env, {target_type}> = __AremEvidence{index}(::std::marker::PhantomData); }}\n"));
            let trait_use_args = arguments
                .iter()
                .map(|ty| self.native(&instance.module, instance.span, ty))
                .collect::<Result<Vec<_>, _>>()?;
            let trait_use = format!(
                "::{path}{}",
                if trait_use_args.is_empty() {
                    String::new()
                } else {
                    format!("<{}>", trait_use_args.join(", "))
                }
            );
            for (method_index, (method, mapping)) in definition.rust_methods.iter().enumerate() {
                if !used_methods.contains(method) {
                    continue;
                }
                let signature = self
                    .bridge_signature(&trait_name, &target, &arguments, method)
                    .map_err(|message| self.error(&instance.module, instance.span, message))?;
                let mut free = BTreeSet::new();
                fn variables(ty: &Type, result: &mut BTreeSet<u32>) {
                    match ty {
                        Type::Variable(id) => {
                            result.insert(*id);
                        }
                        Type::Named { arguments, .. } => {
                            for ty in arguments {
                                variables(ty, result);
                            }
                        }
                        Type::Function(a, b) => {
                            variables(a, result);
                            variables(b, result);
                        }
                    }
                }
                variables(&signature, &mut free);
                let substitutions = free
                    .iter()
                    .map(|id| {
                        (
                            *id,
                            Type::Named {
                                name: format!("@native:T{id}"),
                                arguments: Vec::new(),
                            },
                        )
                    })
                    .collect();
                let signature = substitute(&signature, &substitutions);
                let mut parameters = Vec::new();
                let mut inputs = Vec::new();
                let mut result = &signature;
                while let Some((argument, following, _)) = result.callable_parts() {
                    let name = format!("__arg{}", inputs.len());
                    parameters.push(format!(
                        "{name}: {}",
                        self.native(&instance.module, instance.span, argument)?
                    ));
                    inputs.push(name);
                    result = following;
                }
                if mapping.nullary {
                    inputs.clear();
                }
                let generic = free
                    .iter()
                    .map(|id| format!(", T{id}: 'env"))
                    .collect::<String>();
                output.push_str(&format!("#[allow(dead_code, unused_variables)] fn __arem_bridge_{index}_{method_index}<'env{generic}>({}) -> {} {{ <{target_type} as {trait_use}>::r#{}({}) }}\n", parameters.join(", "), self.native(&instance.module, instance.span, result)?, mapping.name, inputs.join(", ")));
            }
        }
        self.lifetime = saved_lifetime;
        self.named_lifetimes = saved_names;
        Ok(output)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn bridge_closure(
        &mut self,
        module: &PathBuf,
        span: Span,
        trait_name: &str,
        target: &str,
        trait_args: &[Type],
        method: &str,
        ty: &Type,
        arguments: &[String],
    ) -> Result<String, ProjectError> {
        if let Some((argument, result, _)) = ty.callable_parts() {
            let parameter = self.fresh();
            let mut following = arguments.to_vec();
            following.push(parameter.clone());
            let body = self.bridge_closure(
                module, span, trait_name, target, trait_args, method, result, &following,
            )?;
            let native = self.native(module, span, ty)?;
            let argument = self.native(module, span, argument)?;
            Ok(format!(
                "{{ let __bridge: {native} = ::std::boxed::Box::new(move |{parameter}: {argument}| {body}); __bridge }}"
            ))
        } else {
            let index = self.bridge_index(trait_name, target, trait_args);
            let method = self.bridge_method_index(trait_name, method);
            Ok(format!(
                "__arem_bridge_{index}_{method}({})",
                arguments.join(", ")
            ))
        }
    }
}
