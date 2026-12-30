//! Inline concrete partials that are used only as local callees.

use super::*;
use bindings::SymbolMode;

pub(super) fn application_spine(expression: &Expr) -> (&Expr, Vec<&Expr>) {
    let mut callee = expression;
    let mut arguments = Vec::new();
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
    arguments.reverse();
    (callee, arguments)
}

pub(super) fn direct_calls_only(expression: &Expr, name: &str, arity: usize) -> bool {
    call_uses_only(
        expression,
        name,
        &BTreeSet::new(),
        &UseChecks {
            arity: Some(arity),
            forward: None,
            bind: None,
        },
    )
}

pub(super) fn bare_name(mut expression: &Expr) -> Option<&str> {
    while let ExprKind::Annotated {
        expression: inner, ..
    } = &expression.kind
    {
        expression = inner;
    }
    match &expression.kind {
        ExprKind::Name(path) if path.len() == 1 => Some(&path[0]),
        _ => None,
    }
}

type ForwardCheck<'a> = dyn Fn(&Expr, usize, usize, &BTreeSet<String>) -> bool + 'a;

pub(super) struct UseChecks<'a> {
    pub arity: Option<usize>,
    pub forward: Option<&'a ForwardCheck<'a>>,
    pub bind: Option<&'a dyn Fn(&Expr) -> bool>,
}

pub(super) fn call_uses_only(
    expression: &Expr,
    name: &str,
    shadowed: &BTreeSet<String>,
    checks: &UseChecks<'_>,
) -> bool {
    let direct = |expression| call_uses_only(expression, name, shadowed, checks);
    let independent = |expression| !referenced_names(expression).contains(name);
    match &expression.kind {
        ExprKind::Apply { function, argument } => {
            let (callee, arguments) = application_spine(expression);
            if bare_name(callee) == Some(name) {
                return checks.arity.is_some_and(|arity| arguments.len() >= arity)
                    && arguments.into_iter().all(direct);
            }
            if let Some(allowed) = checks.forward
                && arguments
                    .iter()
                    .any(|argument| bare_name(argument) == Some(name))
                && arguments.iter().enumerate().all(|(index, argument)| {
                    if bare_name(argument) == Some(name) {
                        allowed(callee, arguments.len(), index, shadowed)
                    } else {
                        direct(argument)
                    }
                })
            {
                return true;
            }
            direct(function) && direct(argument)
        }
        ExprKind::Let { bindings, body } => {
            let initializers = bindings.iter().all(|binding| {
                if binding.parameters.is_empty() && !binding.recursive {
                    direct(&binding.value)
                } else {
                    independent(&binding.value)
                }
            });
            initializers
                && if checks.forward.is_some() {
                    let mut nested = shadowed.clone();
                    nested.extend(bindings.iter().map(|binding| binding.name.clone()));
                    call_uses_only(body, name, &nested, checks)
                } else {
                    direct(body)
                }
        }
        ExprKind::LetPattern {
            pattern,
            value,
            body,
        } => {
            direct(value)
                && if checks.forward.is_some() {
                    let mut nested = shadowed.clone();
                    crate::syntax::pattern_binding_names(pattern, &mut nested);
                    call_uses_only(body, name, &nested, checks)
                } else {
                    direct(body)
                }
        }
        ExprKind::LetBind { action, body, .. } => {
            (direct(action)
                || (bare_name(action) == Some(name)
                    && checks.bind.is_some_and(|allowed| allowed(expression))))
                && independent(body)
        }
        ExprKind::If {
            condition,
            then_branch,
            else_branch,
        } => direct(condition) && direct(then_branch) && direct(else_branch),
        ExprKind::Match { value, arms } => {
            direct(value)
                && arms.iter().all(|arm| {
                    if checks.forward.is_some() {
                        let mut nested = shadowed.clone();
                        crate::syntax::pattern_binding_names(&arm.pattern, &mut nested);
                        let check = |expr| call_uses_only(expr, name, &nested, checks);
                        arm.guard.as_ref().is_none_or(check) && check(&arm.body)
                    } else {
                        arm.guard.as_ref().is_none_or(direct) && direct(&arm.body)
                    }
                })
        }
        ExprKind::Tuple(elements) => elements.iter().all(direct),
        ExprKind::Binary { left, right, .. } => direct(left) && direct(right),
        ExprKind::Unary { operand, .. }
        | ExprKind::Unsafe(operand)
        | ExprKind::Annotated {
            expression: operand,
            ..
        } => direct(operand),
        // Treat captures and value uses conservatively, even under shadowing.
        _ => independent(expression),
    }
}

impl Generator<'_> {
    pub(super) fn inline_partial(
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
        let (callee, arguments) = application_spine(&binding.value);
        if arguments.is_empty() {
            return Ok(None);
        }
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
        if arguments.len() == 2
            && let Some(name) = self.composition_name(symbol)
            && direct_calls_only(body, &binding.name, 1)
            && let Some(composition) = self.inline_composition(
                module,
                callee,
                &arguments,
                environment,
                substitutions,
                name,
            )?
        {
            return Ok(Some(self.bind_inline_callable(
                module,
                binding,
                statements,
                &composition,
            )));
        }
        let arity = match symbol {
            Symbol::Template(definition) if definition.binding.outlives.is_empty() => {
                recursion::declared_stages(&definition.binding).0.len()
            }
            Symbol::Recursive(function) => function.arity,
            _ => return Ok(None),
        };
        if arguments.len() >= arity
            || !direct_calls_only(body, &binding.name, arity - arguments.len())
        {
            return Ok(None);
        }
        let ty = self.ty(module, callee.span, substitutions);
        if higher_order::has_type_variables(&ty) {
            return Ok(None);
        }
        let mut stage =
            self.symbol_in_mode(module, callee.span, symbol, &ty, SymbolMode::Inline)?;
        let mut remaining = &ty;
        for (index, argument) in arguments.into_iter().enumerate() {
            let (_, result, once) = remaining.callable_parts().expect("checked partial");
            remaining = result;
            let operand = expressions::borrowed_application_operand(argument);
            let code = self.expression(
                module,
                operand.unwrap_or(argument),
                environment,
                substitutions,
            )?;
            stage = self.apply_known_stage(
                &stage,
                &code,
                once,
                operand.is_some(),
                index == 0 && matches!(symbol, Symbol::Template(_)),
            );
        }
        Ok(Some(
            self.bind_inline_callable(module, binding, statements, &stage),
        ))
    }

    fn bind_inline_callable(
        &mut self,
        module: &Path,
        binding: &Binding,
        statements: &mut String,
        stage: &str,
    ) -> Symbol {
        let name = self.fresh();
        let declared = self.mark(module, binding.name_span, name.clone());
        statements.push_str(&self.mark(module, binding.span, format!("let {declared} = {stage};")));
        Symbol::InlineCallable(name)
    }

    pub(super) fn inline_callable_application(
        &mut self,
        module: &PathBuf,
        expression: &Expr,
        environment: &Environment,
        substitutions: &Substitutions,
    ) -> Result<String, ProjectError> {
        let ExprKind::Apply { function, argument } = &expression.kind else {
            unreachable!("application lowering")
        };
        let ty = self.ty(module, function.span, substitutions);
        let (_, _, once) = ty.callable_parts().expect("checked inline application");
        let stage = self.expression(module, function, environment, substitutions)?;
        let operand = expressions::borrowed_application_operand(argument);
        let argument = self.expression(
            module,
            operand.unwrap_or(argument),
            environment,
            substitutions,
        )?;
        // A generic call also works while Rust is inferring the opaque
        // callable type returned by the recursive factory that owns this let.
        Ok(self.apply_inline_stage(&stage, &argument, once, operand.is_some()))
    }

    pub(super) fn apply_inline_stage(
        &mut self,
        stage: &str,
        argument: &str,
        once: bool,
        borrowed_temporary: bool,
    ) -> String {
        let callable = self.fresh();
        let receiver = if once {
            stage.to_owned()
        } else {
            format!("&({stage})")
        };
        if borrowed_temporary {
            let owner = self.fresh();
            format!(
                "{{ let {owner}; let {callable} = {receiver}; {owner} = {argument}; __arem::apply_inline({callable}, &{owner}) }}"
            )
        } else {
            format!(
                "{{ let {callable} = {receiver}; __arem::apply_inline({callable}, {argument}) }}"
            )
        }
    }

    pub(super) fn apply_known_stage(
        &mut self,
        stage: &str,
        argument: &str,
        once: bool,
        borrowed_temporary: bool,
        pure_factory: bool,
    ) -> String {
        if pure_factory
            && !borrowed_temporary
            && argument.contains(".await")
            && crate::codegen::rust_identifiers(argument).contains("await")
        {
            // A pure factory need not live across suspension while its first
            // argument is evaluated.
            let value = self.fresh();
            let call = self.apply_inline_stage(stage, &value, once, false);
            format!("{{ let {value} = {argument}; {call} }}")
        } else {
            self.apply_inline_stage(stage, argument, once, borrowed_temporary)
        }
    }
}
