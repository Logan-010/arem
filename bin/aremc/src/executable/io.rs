//! Concrete IO thunks for local actions with known consumers.

use super::*;
use crate::infer::BindTarget;
use expressions::ClosureMode;

impl Generator<'_> {
    pub(super) fn is_core_io(&self, module: &Path) -> bool {
        self.checked.project.modules[module].bundled_id.as_deref()
            == Some(Path::new("Core/IO.arem"))
    }

    pub(super) fn core_io_function<'a>(&self, symbol: &'a Symbol) -> Option<&'a str> {
        match symbol {
            Symbol::Template(definition) if self.is_core_io(&definition.module) => {
                Some(&definition.binding.name)
            }
            _ => None,
        }
    }

    fn core_io_callee<'a>(
        &self,
        module: &PathBuf,
        callee: &Expr,
        environment: &'a Environment,
    ) -> Option<&'a str> {
        let checked = &self.checked.modules[module];
        if checked.trait_methods.contains_key(&callee.span)
            || checked.generic_trait_methods.contains_key(&callee.span)
        {
            return None;
        }
        self.core_io_function(environment.get(&callee.value_path()?.join("."))?)
    }

    pub(super) fn bind_method(
        &self,
        module: &PathBuf,
        span: Span,
        action_ty: &Type,
    ) -> Result<&MethodRef, ProjectError> {
        let Type::Named { name, .. } = action_ty else {
            return Err(self.error(
                module,
                span,
                "let* specialization requires a concrete action type",
            ));
        };
        match &self.checked.modules[module].bind_methods[&span] {
            BindTarget::Nested { .. } => unreachable!("nested bind has no Monad method"),
            BindTarget::Concrete(method, _) => Ok(method),
            BindTarget::Generic => {
                let key = ("Core.Monad.Monad".into(), name.clone(), vec![]);
                let instance = self
                    .checked
                    .entry()
                    .trait_instances
                    .get(&key)
                    .ok_or_else(|| {
                        self.error(
                            module,
                            span,
                            format!("no executable Monad implementation for {action_ty}"),
                        )
                    })?;
                Ok(&instance.methods["bind"])
            }
        }
    }

    fn is_core_io_bind(
        &self,
        module: &PathBuf,
        expression: &Expr,
        substitutions: &Substitutions,
    ) -> bool {
        let ExprKind::LetBind { action, .. } = &expression.kind else {
            return false;
        };
        if let BindTarget::Nested { io_depth, .. } =
            &self.checked.modules[module].bind_methods[&expression.span]
        {
            return *io_depth > 0;
        }
        let action_ty = self.ty(module, action.span, substitutions);
        matches!(&action_ty, Type::Named { name, .. } if name == crate::stdlib::IO_TYPE)
            && self
                .bind_method(module, expression.span, &action_ty)
                .is_ok_and(|method| self.is_core_io(&method.module))
    }

    pub(super) fn inline_io_binding(
        &mut self,
        module: &PathBuf,
        binding: &Binding,
        body: &Expr,
        environment: &Environment,
        substitutions: &Substitutions,
        statements: &mut String,
    ) -> Result<Option<Symbol>, ProjectError> {
        if binding.recursive
            || !binding.parameters.is_empty()
            || !matches!(
                binding.value.kind,
                ExprKind::Apply { .. } | ExprKind::LetBind { .. } | ExprKind::Annotated { .. }
            )
        {
            return Ok(None);
        }
        let ty = self.ty(module, binding.value.span, substitutions);
        if !matches!(&ty, Type::Named { name, .. } if name == crate::stdlib::IO_TYPE)
            || higher_order::has_type_variables(&ty)
        {
            return Ok(None);
        }
        let checks = partials::UseChecks {
            arity: None,
            forward: Some(&|callee, arity, _, shadowed| {
                arity == 1
                    && callee.value_path().is_some_and(|path| {
                        path.first().is_some_and(|root| !shadowed.contains(root))
                    })
                    && self.core_io_callee(module, callee, environment) == Some("unsafe_perform_io")
            }),
            bind: Some(&|expression| self.is_core_io_bind(module, expression, substitutions)),
        };
        if !partials::call_uses_only(body, &binding.name, &BTreeSet::new(), &checks) {
            return Ok(None);
        }
        let Some(action) =
            self.inline_io_expression(module, &binding.value, environment, substitutions)?
        else {
            return Ok(None);
        };
        let name = self.fresh();
        let declared = self.mark(module, binding.name_span, name.clone());
        statements.push_str(&self.mark(
            module,
            binding.span,
            format!("let {declared} = {action};"),
        ));
        Ok(Some(Symbol::Value { name, ty }))
    }

    pub(super) fn io_action_expression(
        &mut self,
        module: &PathBuf,
        expression: &Expr,
        environment: &Environment,
        substitutions: &Substitutions,
    ) -> Result<String, ProjectError> {
        if let Some(action) =
            self.inline_io_expression(module, expression, environment, substitutions)?
        {
            Ok(action)
        } else {
            self.expression(module, expression, environment, substitutions)
        }
    }

    fn inline_io_expression(
        &mut self,
        module: &PathBuf,
        expression: &Expr,
        environment: &Environment,
        substitutions: &Substitutions,
    ) -> Result<Option<String>, ProjectError> {
        if self.is_core_io_bind(module, expression, substitutions) {
            return self
                .inline_io_bind(module, expression, environment, substitutions)
                .map(Some);
        }
        let (callee, arguments) = partials::application_spine(expression);
        let [argument] = arguments.as_slice() else {
            return Ok(None);
        };
        let action = match self.core_io_callee(module, callee, environment) {
            Some("pure") => {
                let value = self.expression(module, argument, environment, substitutions)?;
                let saved = self.fresh();
                format!("{{ let {saved} = {value}; __arem::IO(move |()| {saved}) }}")
            }
            Some("defer") => {
                let Some((parameters, body)) = function_literal(argument) else {
                    return Ok(None);
                };
                let ty = self.ty(module, argument.span, substitutions);
                let thunk = self.closure_with(
                    module,
                    parameters,
                    body,
                    environment,
                    substitutions,
                    &ty,
                    ClosureMode::InlineLocal,
                )?;
                format!("__arem::IO({thunk})")
            }
            _ => return Ok(None),
        };
        Ok(Some(self.mark(module, expression.span, action)))
    }
}
