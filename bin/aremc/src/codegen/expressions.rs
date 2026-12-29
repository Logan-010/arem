//! Expression generation: applications and expression trees.

use super::*;

impl Generator<'_> {
    pub(super) fn expression(
        &mut self,
        expression: &Expr,
        environment: &Environment,
    ) -> Result<String, Diagnostic> {
        self.expression_with(expression, environment, false)
    }

    pub(super) fn expression_with(
        &mut self,
        expression: &Expr,
        environment: &Environment,
        run_action: bool,
    ) -> Result<String, Diagnostic> {
        let span = expression.span;
        if run_action
            && !matches!(
                expression.kind,
                ExprKind::Let { .. }
                    | ExprKind::If { .. }
                    | ExprKind::Match { .. }
                    | ExprKind::LetPattern { .. }
                    | ExprKind::Annotated { .. }
            )
        {
            let action = self.expression(expression, environment)?;
            return Ok(format!("super::__arem_io::unsafe_perform_io({action})"));
        }
        if self.module.generic_trait_methods.contains_key(&span)
            || self.module.trait_methods.contains_key(&span)
        {
            return Err(error(
                span,
                "first-class trait method values need a library callable adapter; fully apply the method or forward it through a named unary function",
            ));
        }
        match &expression.kind {
            ExprKind::Async(body) => self.async_block(span, body, environment),
            ExprKind::Await(value) => {
                if matches!(&self.expression_types[&value.span], Type::Named { name, .. } if name == crate::stdlib::FOREIGN_ASYNC_TYPE)
                {
                    return self.await_foreign(value, environment);
                }
                let action = io::action_result(&self.expression_types[&value.span]).is_some();
                let value = self.expression(value, environment)?;
                let value = if action {
                    self.io_support.inline = true;
                    format!("super::__arem_io::unsafe_perform_io({value})")
                } else {
                    value
                };
                Ok(format!(
                    "{{ let pending = {value}; super::__arem_future::into_future(pending).await }}"
                ))
            }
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
            ExprKind::String(value) => Ok(format!("{value:?}")),
            ExprKind::Character(value) => Ok(format!("{value:?}")),
            ExprKind::Unit => Ok("()".into()),
            ExprKind::Name(path) => match environment.get(&path.join(".")) {
                Some(Symbol::Local(name)) => Ok(name.clone()),
                Some(Symbol::Initialized(slot)) => {
                    self.initialized.insert(*slot);
                    let name = initialized_slot(*slot);
                    if !self.initializing && owned_initialized_value(self.definitions[slot].ty) {
                        Ok(format!("(*{name})"))
                    } else {
                        Ok(name)
                    }
                }
                Some(Symbol::PureForeign {
                    rust,
                    argument,
                    result,
                    module,
                    ..
                }) => {
                    self.uses_alloc |=
                        argument.contains("::alloc::") || result.contains("::alloc::");
                    let body =
                        pure_application(module.as_deref(), rust, argument, result, "__value");
                    Ok(format!("|__value: {argument}| {body}"))
                }
                Some(Symbol::Function(function)) if function.arity == 1 => {
                    if self.needs_instance(*function)
                        || self
                            .captures
                            .get(function)
                            .is_some_and(|slots| !slots.is_empty())
                    {
                        return Err(error(
                            span,
                            "functions that capture initialized values must be called directly in Rust libraries",
                        ));
                    }
                    self.calls.insert(*function);
                    Ok(function.path())
                }
                Some(Symbol::Function(_)) => Err(error(
                    span,
                    "first-class function values and partial applications are not supported by the initial Rust backend",
                )),
                Some(Symbol::DeferredForeign { declaration, .. }) => {
                    Err(self.unsupported(declaration))
                }
                Some(Symbol::IoHelper(_)) => Err(error(
                    span,
                    "Core.IO helpers must be fully applied in Rust libraries",
                )),
                Some(Symbol::Constructor { nominal, variant }) => {
                    self.constructor(expression, nominal, *variant, None, environment)
                }
                Some(Symbol::Macro { .. }) => Err(error(
                    span,
                    "foreign macros are invoked with an explicit type annotation, not used as values",
                )),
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
                let recursive = records::boxed_recursive_field(field_ty, nominal);
                let value = self.expression(value, environment)?;
                let field = export_name(name, span)?;
                Ok(format!(
                    "{}{}({value}).{field}",
                    if borrowed { "&" } else { "" },
                    if recursive { "*" } else { "" }
                ))
            }
            ExprKind::Match { value, arms } => {
                let selection = if run_action {
                    None
                } else {
                    self.selection(span)?.filter(|_| arms.len() > 1)
                };
                self.match_expression(
                    value,
                    arms,
                    environment,
                    selection.map(|selection| (selection, span)),
                    run_action,
                )
            }
            ExprKind::LetBind {
                parameter,
                action,
                body,
            } => self.monad_bind(span, parameter, action, body, environment),
            ExprKind::LetPattern {
                pattern,
                value,
                body,
            } => {
                // Lower as a single-arm match so pattern coverage, aliases,
                // and alternative bindings reuse the checked match machinery.
                let arm = MatchArm {
                    pattern: pattern.clone(),
                    guard: None,
                    span: body.span,
                    body: body.as_ref().clone(),
                };
                self.match_expression(
                    value,
                    std::slice::from_ref(&arm),
                    environment,
                    None,
                    run_action,
                )
            }
            ExprKind::Function {
                parameters, body, ..
            } => self.closure(parameters, body, &self.expression_types[&span], environment),
            ExprKind::Let { bindings, body } => {
                for binding in bindings {
                    if binding.recursive {
                        return Err(error(
                            binding.span,
                            "recursive local function bindings are not supported by the Rust library backend",
                        ));
                    }
                }
                let mut local = environment.clone();
                let mut statements = Vec::new();
                for binding in bindings {
                    let ty = &self.module.binding_types[&binding.span];
                    // Resolve the RHS before installing the new name, preserving shadowing.
                    let value = if binding.parameters.is_empty() {
                        let value = self.expression(&binding.value, &local)?;
                        if ty.callable_parts().is_some() {
                            self.check_local_callable(ty, binding.span)?;
                        }
                        value
                    } else {
                        self.closure(&binding.parameters, &binding.value, ty, &local)?
                    };
                    let name = self.local();
                    statements.push(format!("let {name} = {value};"));
                    local.insert(binding.name.clone(), Symbol::Local(name.clone()));
                }
                let body = self.expression_with(body, &local, run_action)?;
                Ok(format!("{{ {} {body} }}", statements.join(" ")))
            }
            ExprKind::If {
                condition,
                then_branch,
                else_branch,
            } => {
                let condition = self.expression(condition, environment)?;
                let then_branch = self.expression_with(then_branch, environment, run_action)?;
                let else_branch = self.expression_with(else_branch, environment, run_action)?;
                if !run_action && let Some(selection) = self.selection(span)? {
                    let then_branch = selection.branch(then_branch, 0, 2);
                    let else_branch = selection.branch(else_branch, 1, 2);
                    return self.selected(
                        selection,
                        &format!("if {condition} {{ {then_branch} }} else {{ {else_branch} }}"),
                        span,
                    );
                }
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
            ExprKind::Annotated { expression, .. } => {
                if expression.value_path().is_some_and(|path| {
                    matches!(environment.get(&path.join(".")), Some(Symbol::Macro { .. }))
                }) {
                    let expansion = self.application(expression, environment)?;
                    if run_action {
                        Ok(format!("super::__arem_io::unsafe_perform_io({expansion})"))
                    } else {
                        Ok(expansion)
                    }
                } else {
                    self.expression_with(expression, environment, run_action)
                }
            }
        }
    }
    pub(super) fn application(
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
            let mut inputs = self.captured_arguments(function);
            for argument in arguments.into_iter().rev() {
                inputs.push(self.expression(argument, environment)?);
            }
            return Ok(format!("{}({})", function.path(), inputs.join(", ")));
        }
        if matches!(
            callee.kind,
            ExprKind::Function { .. } | ExprKind::If { .. } | ExprKind::Match { .. }
        ) || matches!(&callee.kind, ExprKind::Unary { operator, .. } if operator == "*")
            || matches!(callee.kind, ExprKind::Field { .. })
                && !callee
                    .value_path()
                    .is_some_and(|path| environment.contains_key(&path.join(".")))
        {
            let closure = self.expression(callee, environment)?;
            return self.callback_application(
                &closure,
                &arguments,
                environment,
                Some(&self.expression_types[&callee.span]),
            );
        }
        let Some(path) = callee.value_path() else {
            return Err(error(
                callee.span,
                "only named, fully applied function calls are supported by the initial Rust backend",
            ));
        };
        let function = match environment.get(&path.join(".")) {
            Some(Symbol::Macro { rust, trust, .. }) => {
                // Arguments are strict: bind each exactly once in source
                // order, then expand. The compiler never sees the expansion;
                // the declared trust level is the boundary.
                let mut names = Vec::new();
                let mut statements = String::new();
                for (index, argument) in arguments.iter().rev().enumerate() {
                    let value = self.expression(argument, environment)?;
                    let name = format!("__macro_{index}");
                    statements.push_str(&format!("let {name} = {value};"));
                    names.push(name);
                }
                let expansion = format!("{rust}!({})", names.join(", "));
                let expansion = if *trust == MacroTrust::Unsafe {
                    // The compiler emits this unsafe block as the trust
                    // boundary; the user declared it, so allow the lint
                    // when the macro happens not to use unsafe itself.
                    format!("#[allow(unused_unsafe)] unsafe {{ {expansion} }}")
                } else {
                    expansion
                };
                return Ok(format!("{{ {statements}{expansion} }}"));
            }
            Some(Symbol::DeferredForeign { rust, declaration }) => {
                return self.deferred_foreign(
                    rust,
                    declaration,
                    callee.span,
                    &arguments,
                    environment,
                );
            }
            Some(Symbol::IoHelper(helper)) => {
                return self.io_helper(*helper, callee.span, &arguments, environment);
            }
            Some(Symbol::PureForeign {
                rust,
                argument,
                result,
                module,
                ..
            }) => {
                let input = self.expression(arguments[0], environment)?;
                self.uses_alloc |= argument.contains("::alloc::") || result.contains("::alloc::");
                return Ok(pure_application(
                    module.as_deref(),
                    rust,
                    argument,
                    result,
                    &input,
                ));
            }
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
            Some(Symbol::Local(name))
                if self.expression_types[&callee.span]
                    .callable_parts()
                    .is_some() =>
            {
                return self.callback_application(
                    name,
                    &arguments,
                    environment,
                    Some(&self.expression_types[&callee.span]),
                );
            }
            Some(Symbol::Local(_) | Symbol::Initialized(_)) => {
                return Err(error(callee.span, "expected a checked callable parameter"));
            }
            None => {
                return Err(error(
                    callee.span,
                    "trait method calls require the executable backend (--emit-rust-bin)",
                ));
            }
        };
        let result = callables::after_arguments(self.definitions[function].ty, function.arity);
        if arguments.len() < function.arity
            || (result.callable_parts().is_some() && !callables::supports_function_result(result))
        {
            return self.partial_application(
                *function,
                callee,
                expression.span,
                &arguments,
                environment,
            );
        }
        self.calls.insert(*function);
        let extra = arguments.len() - function.arity;
        let mut inputs = self.captured_arguments(*function);
        inputs.extend(
            arguments[extra..]
                .iter()
                .rev()
                .map(|argument| self.expression(argument, environment))
                .collect::<Result<Vec<_>, _>>()?,
        );
        let path = self.named_call_path(*function, callee.span)?;
        let code = format!("{path}({})", inputs.join(", "));
        let result =
            callables::after_arguments(&self.expression_types[&callee.span], function.arity);
        self.callback_application(&code, &arguments[..extra], environment, Some(result))
    }
}
