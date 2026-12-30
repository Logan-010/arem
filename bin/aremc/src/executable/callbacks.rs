//! Specialize calls whose source callbacks can stay in concrete Rust storage.

use super::*;
use bindings::SymbolMode;
use expressions::ClosureMode;

#[derive(Clone, Copy)]
pub(super) enum Callback<'a> {
    Literal(&'a [Pattern], &'a Expr),
    Named(Span, &'a Symbol),
    Forwarded(&'a str),
}

impl Generator<'_> {
    pub(super) fn callback_expression(
        &mut self,
        module: &PathBuf,
        callback: Callback<'_>,
        environment: &Environment,
        substitutions: &Substitutions,
        ty: &Type,
    ) -> Result<String, ProjectError> {
        match callback {
            Callback::Literal(parameters, body) => self.closure_with(
                module,
                parameters,
                body,
                environment,
                substitutions,
                ty,
                ClosureMode::InlineLocal,
            ),
            Callback::Named(span, symbol) => {
                self.symbol_in_mode(module, span, symbol, ty, SymbolMode::Inline)
            }
            // Move the non-Copy wrapper, even when its closure is Copy.
            Callback::Forwarded(name) => Ok(self.value_place(name)),
        }
    }

    pub(super) fn composition_name<'a>(&self, symbol: &'a Symbol) -> Option<&'a str> {
        let Symbol::Template(definition) = symbol else {
            return None;
        };
        let name = definition.binding.name.as_str();
        (matches!(name, "compose" | "compose_once")
            && self.checked.project.modules[&definition.module]
                .bundled_id
                .as_deref()
                == Some(Path::new("Core/Function.arem")))
        .then_some(name)
    }

    pub(super) fn inline_composition(
        &mut self,
        module: &PathBuf,
        callee: &Expr,
        arguments: &[&Expr],
        environment: &Environment,
        substitutions: &Substitutions,
        name: &str,
    ) -> Result<Option<String>, ProjectError> {
        let ty = self.ty(module, callee.span, substitutions);
        if higher_order::has_type_variables(&ty) {
            return Ok(None);
        }
        let known = |argument| {
            self.callback_source(module, argument, environment)
                .filter(|callback| !matches!(callback, Callback::Forwarded(_)))
        };
        let (Some(outer), Some(inner)) = (known(arguments[0]), known(arguments[1])) else {
            return Ok(None);
        };
        let (outer_ty, next, _) = ty
            .callable_parts()
            .expect("checked Core.Function composition");
        let (inner_ty, _, _) = next
            .callable_parts()
            .expect("checked Core.Function composition");
        let outer =
            self.callback_expression(module, outer, environment, substitutions, outer_ty)?;
        let inner =
            self.callback_expression(module, inner, environment, substitutions, inner_ty)?;
        let composition = format!("__arem::{name}({outer}, {inner})");
        let Some(value) = arguments.get(2) else {
            return Ok(Some(composition));
        };
        let operand = expressions::borrowed_application_operand(value);
        let value =
            self.expression(module, operand.unwrap_or(value), environment, substitutions)?;
        Ok(Some(self.apply_inline_stage(
            &composition,
            &value,
            name == "compose_once",
            operand.is_some(),
        )))
    }

    pub(super) fn callback_source<'a>(
        &self,
        module: &PathBuf,
        argument: &'a Expr,
        environment: &'a Environment,
    ) -> Option<Callback<'a>> {
        if let Some((parameters, body)) = function_literal(argument) {
            return (parameters.len() == 1).then_some(Callback::Literal(parameters, body));
        }
        let (callee, arguments) = partials::application_spine(argument);
        let checked = &self.checked.modules[module];
        if !arguments.is_empty()
            || checked.trait_methods.contains_key(&callee.span)
            || checked.generic_trait_methods.contains_key(&callee.span)
        {
            return None;
        }
        let name = callee.value_path()?.join(".");
        let symbol = environment.get(&name)?;
        match symbol {
            Symbol::InlineCallback(name) => Some(Callback::Forwarded(name)),
            Symbol::Template(definition)
                if !definition.binding.recursive
                    && definition.binding.outlives.is_empty()
                    && source_stages(&definition.binding).0.len() == 1 =>
            {
                Some(Callback::Named(callee.span, symbol))
            }
            _ => None,
        }
    }

    fn callback_stays_inline(
        &self,
        definition: &Definition,
        index: usize,
        substitutions: &Substitutions,
        fuel: &std::cell::Cell<usize>,
    ) -> bool {
        let (parameters, body) = source_stages(&definition.binding);
        let module = &definition.module;
        let checked = &self.checked.modules[module];
        let Some(CheckedPattern::Binding { name, .. }) =
            checked.checked_patterns.get(&parameters[index].span)
        else {
            return false;
        };
        if fuel.get() == 0 {
            return false;
        }
        fuel.set(fuel.get() - 1);
        let mut shadowed = BTreeSet::new();
        for parameter in parameters {
            crate::syntax::pattern_binding_names(parameter, &mut shadowed);
        }
        partials::call_uses_only(
            body,
            name,
            &shadowed,
            &partials::UseChecks {
                arity: Some(1),
                bind: None,
                forward: Some(&|callee, arity, index, shadowed| {
                    if checked.trait_methods.contains_key(&callee.span)
                        || checked.generic_trait_methods.contains_key(&callee.span)
                    {
                        return false;
                    }
                    let Some(path) = callee.value_path() else {
                        return false;
                    };
                    if path.first().is_some_and(|name| shadowed.contains(name)) {
                        return false;
                    }
                    let Some(Symbol::Template(target)) =
                        definition.environment.get(&path.join("."))
                    else {
                        return false;
                    };
                    if target.binding.recursive
                        || !target.binding.outlives.is_empty()
                        || source_stages(&target.binding).0.len() != arity
                    {
                        return false;
                    }
                    let ty = self.ty(module, callee.span, substitutions);
                    if higher_order::has_type_variables(&ty) {
                        return false;
                    }
                    let mut stage = &ty;
                    for _ in 0..index {
                        let Some((_, next, _)) = stage.callable_parts() else {
                            return false;
                        };
                        stage = next;
                    }
                    if !stage
                        .callable_parts()
                        .is_some_and(|(input, _, _)| input.callable_parts().is_some())
                    {
                        return false;
                    }
                    let Ok(substitutions) =
                        self.template_substitutions(module, callee.span, target, &ty)
                    else {
                        return false;
                    };
                    self.callback_stays_inline(target, index, &substitutions, fuel)
                }),
            },
        )
    }

    pub(super) fn higher_order_application(
        &mut self,
        module: &PathBuf,
        callee: &Expr,
        arguments: &[&Expr],
        environment: &Environment,
        substitutions: &Substitutions,
        symbol: &Symbol,
    ) -> Result<Option<String>, ProjectError> {
        let Symbol::Template(definition) = symbol else {
            unreachable!("known higher-order application")
        };
        let (parameters, _) = source_stages(&definition.binding);
        if arguments.len() != parameters.len() || !definition.binding.outlives.is_empty() {
            return Ok(None);
        }
        let ty = self.ty(module, callee.span, substitutions);
        if higher_order::has_type_variables(&ty) {
            return Ok(None);
        }
        let mut inline_parameters = Vec::new();
        let mut stages = Vec::new();
        let mut remaining = &ty;
        let mut template_substitutions = None;
        for (index, (parameter, argument)) in parameters.iter().zip(arguments).enumerate() {
            let Some((input, result, once)) = remaining.callable_parts() else {
                return Ok(None);
            };
            remaining = result;
            let mut callback = input
                .callable_parts()
                .and_then(|_| self.callback_source(module, argument, environment));
            if callback.is_some() {
                if template_substitutions.is_none() {
                    template_substitutions =
                        Some(self.template_substitutions(module, callee.span, definition, &ty)?);
                }
                let specialized = template_substitutions.as_ref().unwrap();
                if self.callback_stays_inline(
                    definition,
                    index,
                    specialized,
                    &std::cell::Cell::new(128),
                ) {
                    inline_parameters.push(parameter.span);
                } else {
                    callback = None;
                }
            }
            stages.push((argument, input, once, callback));
        }
        if inline_parameters.is_empty() {
            return Ok(None);
        }

        let mut stage = self.symbol_in_mode(
            module,
            callee.span,
            symbol,
            &ty,
            SymbolMode::InlineCallbacks(&inline_parameters),
        )?;
        for (index, (argument, input, once, callback)) in stages.into_iter().enumerate() {
            let operand = expressions::borrowed_application_operand(argument);
            let code = match callback {
                Some(callback) => {
                    let code = self.callback_expression(
                        module,
                        callback,
                        environment,
                        substitutions,
                        input,
                    )?;
                    if matches!(callback, Callback::Forwarded(_)) {
                        code
                    } else {
                        format!("__arem::InlineCallback({code})")
                    }
                }
                None => self.expression(
                    module,
                    operand.unwrap_or(argument),
                    environment,
                    substitutions,
                )?,
            };
            stage = self.apply_known_stage(&stage, &code, once, operand.is_some(), index == 0);
        }
        Ok(Some(stage))
    }
}
