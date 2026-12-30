//! Binding lowering: foreign closures, bindings, and symbol resolution.

use super::*;

#[derive(Clone, Copy)]
pub(super) enum SymbolMode<'a> {
    Value,
    Applied(&'a [recursion::RecursiveArgument]),
    Inline,
    InlineCallbacks(&'a [Span]),
    PointerReturn,
}

impl Generator<'_> {
    fn check_native_bounds(
        &self,
        module: &PathBuf,
        span: Span,
        substitutions: &Substitutions,
    ) -> Result<String, ProjectError> {
        let Some(binding) = self.checked.modules[module]
            .bindings
            .iter()
            .find(|binding| binding.span == span)
        else {
            return Ok(String::new());
        };
        let mut checks = String::new();
        for predicate in &binding.predicates {
            let definition = &self.checked.entry().traits[&predicate.trait_name];
            if definition.rust_checked_bound() {
                let ty = substitute(&predicate.self_type, substitutions);
                let native = self.native(module, span, &ty)?;
                checks.push_str(&crate::codegen::rust_bound_check(
                    definition.rust.as_deref().unwrap(),
                    &native,
                ));
            }
        }
        Ok(checks)
    }

    pub(super) fn foreign_closure(
        &mut self,
        definition: &ForeignDefinition,
        ty: &Type,
        arguments: &[(String, Type)],
    ) -> Result<String, ProjectError> {
        let module = &definition.module;
        let span = definition.declaration.span;
        if definition.declaration.asynchronous {
            return Err(self.error(
                module,
                span,
                "await a fully applied foreign async call directly",
            ));
        }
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
            let (argument, result) = crate::infer::pure_signature(
                &self.checked.modules[module].binding_types[&span],
                &self.checked.entry().types,
                false,
                "",
            )
            .expect("checked pure signature");
            return Ok(crate::codegen::pure_call(
                self.checked.project.modules[module].bundled_id.as_deref(),
                &definition.declaration.rust,
                &argument,
                &result,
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
        let path = &definition.declaration.rust;
        let call = crate::codegen::bundled_foreign_call(
            self.checked.project.modules[module].bundled_id.as_deref(),
            path,
            &args,
            false,
        )
        .unwrap_or_else(|| format!("{path}({args})"));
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
    /// Build the definition-site capture environment for a binding: the
    /// enclosing environment plus resolved trait methods, which are
    /// definition-site dependencies just like imported functions. Shared by
    /// single bindings and mutual-recursion group members.
    pub(super) fn binding_environment(
        &self,
        module: &PathBuf,
        binding: &Binding,
        environment: &Environment,
    ) -> Environment {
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
        captured
    }
    pub(super) fn binding(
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
        let environment = &self.binding_environment(module, binding, environment);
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
            let start = statements.len();
            let value = self.stage_expression(
                module,
                &binding.value,
                environment,
                substitutions,
                statements,
            )?;
            let value = self.move_staged(value, statements);
            self.mark_tail(module, binding.span, statements, start);
            return Ok(value);
        }
        let ty = substitute(
            &self.checked.modules[module].binding_types[&binding.span],
            substitutions,
        );
        let native = self.native(module, binding.span, &ty)?;
        let value = self.expression(module, &binding.value, environment, substitutions)?;
        let variable = self.fresh();
        let declared = self.mark(module, binding.name_span, variable.clone());
        let start = statements.len();
        if ty.callable_parts().is_some() && higher_order::has_variables(&ty) {
            // Rust infers the regions of a runtime callable from its
            // construction; an explicit trait object annotation can turn
            // an inferred input lifetime into a higher-ranked one.
            statements.push_str(&format!("let {declared} = {value};\n"));
        } else {
            statements.push_str(&format!("let {declared}: {native} = {value};\n"));
        }
        self.mark_tail(module, binding.span, statements, start);
        Ok(Symbol::Value { name: variable, ty })
    }
    pub(super) fn symbol(
        &mut self,
        module: &PathBuf,
        span: Span,
        symbol: &Symbol,
        ty: &Type,
    ) -> Result<String, ProjectError> {
        self.symbol_in_mode(module, span, symbol, ty, SymbolMode::Value)
    }

    pub(super) fn symbol_in_mode(
        &mut self,
        module: &PathBuf,
        span: Span,
        symbol: &Symbol,
        ty: &Type,
        mode: SymbolMode<'_>,
    ) -> Result<String, ProjectError> {
        match symbol {
            Symbol::Staged(function) => self.staged_function(function, ty),
            Symbol::Bridge {
                trait_name,
                target,
                arguments,
                method,
            } => {
                self.used_bridges.insert((
                    trait_name.clone(),
                    target.clone(),
                    arguments.clone(),
                    method.clone(),
                ));
                self.bridge_closure(module, span, trait_name, target, arguments, method, ty, &[])
            }
            Symbol::TraitCaptures(_) => Err(self.error(
                module,
                span,
                "internal trait capture cannot be used as a value",
            )),
            Symbol::Value { name, .. } | Symbol::InlineCallable(name) => Ok(self.value_place(name)),
            Symbol::InlineCallback(name) => Ok(format!("({}).0", self.value_place(name))),
            Symbol::Recursive(function) => {
                if &function.ty != ty {
                    return Err(self.error(
                        module,
                        span,
                        "recursive calls must use the same concrete specialization",
                    ));
                }
                function.render(self, module, span, mode)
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
                        "{{ let __constructor: {native} = ::std::boxed::Box::new(|__payload: {argument}| __AremType{index}::{}({payload})); __constructor }}",
                        self.variant_member(name, *variant)
                    ))
                } else {
                    Ok(format!(
                        "__AremType{index}::{}",
                        self.variant_member(name, *variant)
                    ))
                }
            }
            Symbol::Foreign(definition) => {
                let declared = definition.declaration.span;
                let signature = &self.checked.modules[&definition.module].binding_types[&declared];
                let mut substitutions = Substitutions::new();
                specialize(signature, ty, &mut substitutions);
                let bounds =
                    self.check_native_bounds(&definition.module, declared, &substitutions)?;
                let code = self.foreign_closure(definition, ty, &[])?;
                Ok(if bounds.is_empty() {
                    code
                } else {
                    format!("{{ {bounds} {code} }}")
                })
            }
            Symbol::Macro { .. } => Err(self.error(
                module,
                span,
                "foreign macros are invoked with an explicit type annotation, not used as values",
            )),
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
                let substitutions = self.template_substitutions(module, span, definition, ty)?;
                let bounds = self.check_native_bounds(
                    &definition.module,
                    definition.binding.span,
                    &substitutions,
                )?;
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
                    self.recursive_function(definition, &substitutions, ty, mode)
                } else if matches!(
                    mode,
                    SymbolMode::Inline | SymbolMode::InlineCallbacks(_) | SymbolMode::PointerReturn
                ) {
                    let (parameters, body) = source_stages(&definition.binding);
                    let closure_mode = match mode {
                        SymbolMode::InlineCallbacks(callbacks) => {
                            expressions::ClosureMode::InlineCallbacks(callbacks)
                        }
                        SymbolMode::PointerReturn => expressions::ClosureMode::PointerReturn,
                        _ => expressions::ClosureMode::InlineLocal,
                    };
                    self.closure_with(
                        &definition.module,
                        parameters,
                        body,
                        &definition.environment,
                        &substitutions,
                        ty,
                        closure_mode,
                    )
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
                    self.mark(
                        &definition.module,
                        definition.binding.span,
                        format!("{{ {bounds} {captures} {code} }}"),
                    )
                })
            }
        }
    }

    pub(super) fn template_substitutions(
        &self,
        module: &PathBuf,
        span: Span,
        definition: &Definition,
        ty: &Type,
    ) -> Result<Substitutions, ProjectError> {
        let template = substitute(
            &self.checked.modules[&definition.module].binding_types[&definition.binding.span],
            &definition.substitutions,
        );
        let mut substitutions = definition.substitutions.clone();
        if let Some(arguments) = self.checked.modules[module].monad_call_arguments.get(&span) {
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
                return Ok(substitutions);
            }
        }
    }
}
