//! First-class function pointers for proven captureless callable values.

use super::*;
use bindings::SymbolMode;
use callbacks::Callback;

fn pointer_signature(ty: &Type) -> bool {
    matches!(ty, Type::Function(input, output)
        if recursion::tail_scalar(input) && recursion::tail_scalar(output))
}

impl Generator<'_> {
    pub(super) fn native_function_pointer(
        &self,
        module: &PathBuf,
        span: Span,
        ty: &Type,
    ) -> Result<String, ProjectError> {
        let (input, output, _) = ty.callable_parts().expect("checked function pointer");
        let input = self.native(module, span, input)?;
        let output = self.native(module, span, output)?;
        Ok(format!("fn({input}) -> {output}"))
    }

    fn captureless_result(
        &self,
        module: &PathBuf,
        expression: &Expr,
        environment: &Environment,
        shadowed: &BTreeSet<String>,
    ) -> bool {
        match &expression.kind {
            ExprKind::If {
                then_branch,
                else_branch,
                ..
            } => {
                self.captureless_result(module, then_branch, environment, shadowed)
                    && self.captureless_result(module, else_branch, environment, shadowed)
            }
            ExprKind::Match { arms, .. } => arms.iter().all(|arm| {
                let mut local = shadowed.clone();
                crate::syntax::pattern_binding_names(&arm.pattern, &mut local);
                self.captureless_result(module, &arm.body, environment, &local)
            }),
            ExprKind::Annotated { expression, .. } => {
                self.captureless_result(module, expression, environment, shadowed)
            }
            _ => {
                if expression
                    .value_path()
                    .is_some_and(|path| path.first().is_some_and(|name| shadowed.contains(name)))
                {
                    return false;
                }
                let (module, parameters, body) =
                    match self.callback_source(module, expression, environment) {
                        Some(Callback::Literal(parameters, body)) => (module, parameters, body),
                        Some(Callback::Named(_, Symbol::Template(definition))) => {
                            let (parameters, body) = source_stages(&definition.binding);
                            (&definition.module, parameters, body)
                        }
                        _ => return false,
                    };
                let mut parameters_names = BTreeSet::new();
                for parameter in parameters {
                    crate::syntax::pattern_binding_names(parameter, &mut parameters_names);
                }
                let checked = &self.checked.modules[module];
                let inside =
                    |span: &Span| body.span.start <= span.start && span.end <= body.span.end;
                // Require a self-contained body, including its implicit trait
                // and Monad dependencies, before asking Rust to coerce it.
                referenced_names(body).is_subset(&parameters_names)
                    && !checked.trait_methods.keys().any(inside)
                    && !checked.generic_trait_methods.keys().any(inside)
                    && !checked.bind_methods.keys().any(inside)
            }
        }
    }

    pub(super) fn pointer_result_expression(
        &mut self,
        module: &PathBuf,
        expression: &Expr,
        environment: &Environment,
        substitutions: &Substitutions,
    ) -> Result<String, ProjectError> {
        let code = match &expression.kind {
            ExprKind::If {
                condition,
                then_branch,
                else_branch,
            } => {
                let condition = self.expression(module, condition, environment, substitutions)?;
                let yes = self.pointer_result_expression(
                    module,
                    then_branch,
                    environment,
                    substitutions,
                )?;
                let no = self.pointer_result_expression(
                    module,
                    else_branch,
                    environment,
                    substitutions,
                )?;
                let selected = self.fresh();
                format!(
                    "{{ let {selected} = {condition}; if {selected} {{ {yes} }} else {{ {no} }} }}"
                )
            }
            ExprKind::Match { value, arms } => self.match_expression_with(
                module,
                value,
                arms,
                environment,
                substitutions,
                |generator, body, local| {
                    generator.pointer_result_expression(module, body, local, substitutions)
                },
            )?,
            ExprKind::Annotated { expression, .. } => {
                return self.pointer_result_expression(
                    module,
                    expression,
                    environment,
                    substitutions,
                );
            }
            _ => {
                let ty = self.ty(module, expression.span, substitutions);
                let native = self.native_function_pointer(module, expression.span, &ty)?;
                let callback = self
                    .callback_source(module, expression, environment)
                    .expect("proved captureless result");
                let closure =
                    self.callback_expression(module, callback, environment, substitutions, &ty)?;
                let pointer = self.fresh();
                format!("{{ let {pointer}: {native} = {closure}; {pointer} }}")
            }
        };
        Ok(self.mark(module, expression.span, code))
    }

    fn pointer_factory(
        &mut self,
        module: &PathBuf,
        callee: &Expr,
        arguments: &[&Expr],
        environment: &Environment,
        substitutions: &Substitutions,
        symbol: &Symbol,
    ) -> Result<Option<String>, ProjectError> {
        let Symbol::Template(definition) = symbol else {
            return Ok(None);
        };
        let (parameters, body) = source_stages(&definition.binding);
        if definition.binding.recursive
            || !definition.binding.outlives.is_empty()
            || arguments.is_empty()
            || arguments.len() != parameters.len()
        {
            return Ok(None);
        }
        let ty = self.ty(module, callee.span, substitutions);
        if higher_order::has_type_variables(&ty) {
            return Ok(None);
        }
        let mut result = &ty;
        let mut modes = Vec::new();
        for _ in parameters {
            let Some((_, rest, once)) = result.callable_parts() else {
                return Ok(None);
            };
            result = rest;
            modes.push(once);
        }
        if !pointer_signature(result) {
            return Ok(None);
        }
        let mut shadowed = BTreeSet::new();
        for parameter in parameters {
            crate::syntax::pattern_binding_names(parameter, &mut shadowed);
        }
        if !self.captureless_result(&definition.module, body, &definition.environment, &shadowed) {
            return Ok(None);
        }
        let mut stage =
            self.symbol_in_mode(module, callee.span, symbol, &ty, SymbolMode::PointerReturn)?;
        for (index, (argument, once)) in arguments.iter().zip(modes).enumerate() {
            let operand = expressions::borrowed_application_operand(argument);
            let value = self.expression(
                module,
                operand.unwrap_or(argument),
                environment,
                substitutions,
            )?;
            stage = self.apply_known_stage(&stage, &value, once, operand.is_some(), index == 0);
        }
        Ok(Some(stage))
    }

    pub(super) fn apply_pointer_return(
        &mut self,
        module: &PathBuf,
        callee: &Expr,
        arguments: &[&Expr],
        environment: &Environment,
        substitutions: &Substitutions,
        symbol: &Symbol,
    ) -> Result<Option<String>, ProjectError> {
        let Some((value, factory_arguments)) = arguments.split_last() else {
            return Ok(None);
        };
        let Some(pointer) = self.pointer_factory(
            module,
            callee,
            factory_arguments,
            environment,
            substitutions,
            symbol,
        )?
        else {
            return Ok(None);
        };
        let value = self.expression(module, value, environment, substitutions)?;
        Ok(Some(
            self.apply_inline_stage(&pointer, &value, false, false),
        ))
    }

    pub(super) fn pointer_binding(
        &mut self,
        module: &PathBuf,
        binding: &Binding,
        body: &Expr,
        environment: &Environment,
        substitutions: &Substitutions,
        statements: &mut String,
    ) -> Result<Option<Symbol>, ProjectError> {
        if binding.recursive || !binding.parameters.is_empty() {
            return Ok(None);
        }
        let ty = self.ty(module, binding.value.span, substitutions);
        if !pointer_signature(&ty) || !partials::direct_calls_only(body, &binding.name, 1) {
            return Ok(None);
        }
        let pointer =
            if self.captureless_result(module, &binding.value, environment, &BTreeSet::new()) {
                self.pointer_result_expression(module, &binding.value, environment, substitutions)?
            } else {
                let (callee, arguments) = partials::application_spine(&binding.value);
                let checked = &self.checked.modules[module];
                if checked.trait_methods.contains_key(&callee.span)
                    || checked.generic_trait_methods.contains_key(&callee.span)
                {
                    return Ok(None);
                }
                let Some(symbol) = callee
                    .value_path()
                    .and_then(|path| environment.get(&path.join(".")))
                else {
                    return Ok(None);
                };
                let Some(pointer) = self.pointer_factory(
                    module,
                    callee,
                    &arguments,
                    environment,
                    substitutions,
                    symbol,
                )?
                else {
                    return Ok(None);
                };
                pointer
            };
        let native = self.native_function_pointer(module, binding.span, &ty)?;
        let name = self.fresh();
        let declared = self.mark(module, binding.name_span, name.clone());
        statements.push_str(&self.mark(
            module,
            binding.span,
            format!("let {declared}: {native} = {pointer};"),
        ));
        Ok(Some(Symbol::InlineCallable(name)))
    }
}
