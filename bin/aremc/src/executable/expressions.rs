//! Expression lowering: closures, values, and expression trees.

use super::*;

#[derive(Clone, Copy)]
pub(super) enum ClosureMode<'a> {
    Boxed,
    RunAction,
    Inline,
    InlineTail(&'a recursion::RecursiveFunction, &'a [String]),
    InlineAction,
    InlineLocal,
    InlineCallbacks(&'a [Span]),
    PointerReturn,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum IoPosition {
    Boxed,
    Inline,
    Run,
}

pub(super) fn borrowed_application_operand(argument: &Expr) -> Option<&Expr> {
    match &argument.kind {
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
            Some(operand)
        }
        _ => None,
    }
}

impl Generator<'_> {
    pub(super) fn fresh(&mut self) -> String {
        let name = format!("__value_{}", self.next);
        self.next += 1;
        name
    }
    pub(super) fn value_place(&self, name: &str) -> String {
        self.value_aliases
            .get(name)
            .cloned()
            .unwrap_or_else(|| name.into())
    }
    pub(super) fn closure(
        &mut self,
        module: &PathBuf,
        parameters: &[Pattern],
        body: &Expr,
        environment: &Environment,
        substitutions: &Substitutions,
        ty: &Type,
    ) -> Result<String, ProjectError> {
        self.closure_with(
            module,
            parameters,
            body,
            environment,
            substitutions,
            ty,
            ClosureMode::Boxed,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn closure_with(
        &mut self,
        module: &PathBuf,
        parameters: &[Pattern],
        body: &Expr,
        environment: &Environment,
        substitutions: &Substitutions,
        ty: &Type,
        mode: ClosureMode<'_>,
    ) -> Result<String, ProjectError> {
        let run_action = matches!(mode, ClosureMode::RunAction | ClosureMode::InlineAction);
        if parameters.is_empty() {
            if matches!(mode, ClosureMode::PointerReturn) {
                return self.pointer_result_expression(module, body, environment, substitutions);
            }
            if let ClosureMode::InlineTail(function, inputs) = mode {
                return self.curried_tail_body(
                    module,
                    body,
                    environment,
                    substitutions,
                    function,
                    inputs,
                );
            }
            return self.expression_with(module, body, environment, substitutions, run_action);
        }
        let worker_input = Type::Named {
            name: "Unit".into(),
            arguments: vec![],
        };
        let worker_result = ty.worker_result();
        let (argument, result, once) = if let Some(result) = worker_result {
            (&worker_input, result, true)
        } else {
            ty.callable_parts().expect("checked closure")
        };
        let next_mode = if worker_result.is_some() {
            ClosureMode::RunAction
        } else {
            mode
        };
        let parameter = self.fresh();
        let inline_parameter = matches!(mode, ClosureMode::InlineCallbacks(callbacks)
            if callbacks.contains(&parameters[0].span));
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
        let code = match self.checked.modules[module].checked_patterns[&parameters[0].span].clone()
        {
            // A bare binding keeps the direct fast path, byte-identical to a
            // classic annotated parameter.
            CheckedPattern::Binding { name, .. } => {
                let mut local = environment.clone();
                if name != "_" {
                    let symbol = if inline_parameter {
                        Symbol::InlineCallback(parameter.clone())
                    } else {
                        Symbol::Value {
                            name: parameter.clone(),
                            ty: argument.clone(),
                        }
                    };
                    local.insert(name, symbol);
                }
                self.closure_with(
                    module,
                    &parameters[1..],
                    body,
                    &local,
                    substitutions,
                    result,
                    next_mode,
                )
            }
            // A richer pattern re-matches the argument so the body sees only
            // the names the pattern binds.
            checked => self.parameter_match(
                module,
                checked,
                &parameter,
                environment,
                body,
                substitutions,
                |generator, local| {
                    generator.closure_with(
                        module,
                        &parameters[1..],
                        body,
                        local,
                        substitutions,
                        result,
                        next_mode,
                    )
                },
            ),
        }?;
        let argument = if inline_parameter {
            "__arem::InlineCallback<_>".into()
        } else {
            self.native(module, parameters[0].span, argument)?
        };
        self.value_aliases = saved_aliases;
        let names = code
            .split(|character: char| !character.is_alphanumeric() && character != '_')
            .collect::<BTreeSet<_>>();
        let captures = captures
            .into_iter()
            .filter(|(alias, _)| names.contains(alias.as_str()))
            .map(|(_, declaration)| declaration)
            .collect::<String>();
        let mut pattern = &parameters[0];
        while let crate::syntax::PatternKind::Annotated { pattern: inner, .. } = &pattern.kind {
            pattern = inner;
        }
        let span = match &pattern.kind {
            crate::syntax::PatternKind::Binding(binding) => binding.span,
            _ => pattern.span,
        };
        let parameter = self.mark(module, span, parameter);
        let inline_local = matches!(
            mode,
            ClosureMode::InlineLocal | ClosureMode::InlineCallbacks(_) | ClosureMode::PointerReturn
        );
        let inline = inline_local
            || matches!(
                mode,
                ClosureMode::Inline | ClosureMode::InlineAction | ClosureMode::InlineTail(..)
            );
        let returns = if matches!(mode, ClosureMode::PointerReturn) && parameters.len() == 1 {
            let result = self.native_function_pointer(module, body.span, result)?;
            format!(" -> {result}")
        } else if inline && parameters.len() == 1 && !(inline_local && once) {
            let result = self.native(module, body.span, result)?;
            format!(" -> {result}")
        } else {
            String::new()
        };
        let closure = if inline_local && once {
            // Even a capture-free consuming callable must be moved at its use.
            let token = self.fresh();
            format!(
                "{{ let {token} = __AremOnce; move |{parameter}: {argument}|{returns} {{ let _consumed = {token}; {code} }} }}"
            )
        } else if worker_result.is_some() && returns.is_empty() {
            format!("move || {{ let {parameter}: () = (); {code} }}")
        } else {
            format!("move |{parameter}: {argument}|{returns} {{ {code} }}")
        };
        if inline_local && !once {
            return Ok(format!(
                "{{ {captures} __arem::reusable_inline({closure}) }}"
            ));
        }
        if inline {
            return Ok(format!("{{ {captures} {closure} }}"));
        }
        let native = self.native(module, body.span, ty)?;
        Ok(format!(
            "{{ {captures} let __closure: {native} = ::std::boxed::Box::new({closure}); __closure }}"
        ))
    }

    /// Lower a non-bare parameter by re-matching its runtime value. Each
    /// alternative binds the same name set (the checker enforces this), so the
    /// continuation is rendered once per alternative against the names that
    /// alternative binds. `body` is the source expression for the free-name
    /// analysis that decides which Rust bindings may be underscore-prefixed.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn parameter_match<F>(
        &mut self,
        module: &PathBuf,
        checked: CheckedPattern,
        runtime: &str,
        environment: &Environment,
        body: &Expr,
        substitutions: &Substitutions,
        mut render: F,
    ) -> Result<String, ProjectError>
    where
        F: FnMut(&mut Self, &Environment) -> Result<String, ProjectError>,
    {
        let alternatives = match checked {
            CheckedPattern::Alternatives(alternatives) => alternatives,
            other => vec![other],
        };
        // Names the body never reads stay underscore-prefixed in Rust, where
        // an unused binding is a warning.
        let mut used = BTreeSet::new();
        crate::syntax::free_names(body, &|name| environment.contains_key(name), &mut used);
        let mut branches = String::new();
        for alternative in alternatives {
            let mut local = environment.clone();
            let mut conditions = Vec::new();
            let mut boxes = Vec::new();
            let pattern = self.native_pattern(
                &alternative,
                &mut local,
                substitutions,
                &mut conditions,
                &mut boxes,
                &used,
                false,
            );
            let body_code = self.boxed_rest(
                module,
                &boxes,
                &local,
                substitutions,
                &used,
                false,
                |generator, local| render(generator, local),
            )?;
            let guard = if boxes.is_empty() && conditions.is_empty() {
                String::new()
            } else {
                let guard = self.box_guards(
                    module,
                    &boxes,
                    &local,
                    &conditions,
                    None,
                    substitutions,
                    &used,
                )?;
                format!(" if {guard}")
            };
            branches.push_str(&format!("{pattern}{guard} => {{ {body_code} }},"));
        }
        Ok(format!(
            "#[allow(unreachable_patterns)] match {runtime} {{ {branches} _ => unreachable!(\"checked exhaustive Arem parameter pattern\") }}"
        ))
    }

    pub(super) fn expression(
        &mut self,
        module: &PathBuf,
        expression: &Expr,
        environment: &Environment,
        substitutions: &Substitutions,
    ) -> Result<String, ProjectError> {
        self.expression_with(module, expression, environment, substitutions, false)
    }

    pub(super) fn expression_with(
        &mut self,
        module: &PathBuf,
        expression: &Expr,
        environment: &Environment,
        substitutions: &Substitutions,
        run_action: bool,
    ) -> Result<String, ProjectError> {
        self.expression_in_position(
            module,
            expression,
            environment,
            substitutions,
            run_action,
            None,
        )
    }

    pub(super) fn expression_in_position(
        &mut self,
        module: &PathBuf,
        expression: &Expr,
        environment: &Environment,
        substitutions: &Substitutions,
        run_action: bool,
        tail: Option<&mut recursion::TailLoop<'_>>,
    ) -> Result<String, ProjectError> {
        let code = self.lower_expression(
            module,
            expression,
            environment,
            substitutions,
            if run_action {
                IoPosition::Run
            } else {
                IoPosition::Boxed
            },
            tail,
        )?;
        Ok(self.mark(module, expression.span, code))
    }

    pub(super) fn inline_io_bind(
        &mut self,
        module: &PathBuf,
        expression: &Expr,
        environment: &Environment,
        substitutions: &Substitutions,
    ) -> Result<String, ProjectError> {
        let code = self.lower_expression(
            module,
            expression,
            environment,
            substitutions,
            IoPosition::Inline,
            None,
        )?;
        Ok(self.mark(module, expression.span, code))
    }

    fn lower_expression(
        &mut self,
        module: &PathBuf,
        expression: &Expr,
        environment: &Environment,
        substitutions: &Substitutions,
        io_position: IoPosition,
        mut tail: Option<&mut recursion::TailLoop<'_>>,
    ) -> Result<String, ProjectError> {
        let span = expression.span;
        let run_action = io_position == IoPosition::Run;
        // Run the continuation's action inside its lexical scopes. Returning a
        // boxed action first would let a borrow escape a local let or match arm.
        if run_action
            && !matches!(
                expression.kind,
                ExprKind::Let { .. }
                    | ExprKind::LetBind { .. }
                    | ExprKind::If { .. }
                    | ExprKind::Match { .. }
                    | ExprKind::LetPattern { .. }
                    | ExprKind::Annotated { .. }
            )
        {
            let action =
                self.io_action_expression(module, expression, environment, substitutions)?;
            return Ok(format!("__arem::run({action})"));
        }
        match &expression.kind {
            ExprKind::Unsafe(body) => {
                self.expression_in_position(module, body, environment, substitutions, false, tail)
            }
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
            ExprKind::String(value) => Ok(format!("{value:?}")),
            ExprKind::Character(value) => Ok(format!("{value:?}")),
            ExprKind::Boolean(value) => Ok(value.to_string()),
            ExprKind::Unit => Ok("()".into()),
            ExprKind::Async(body) => {
                self.async_block(module, span, body, environment, substitutions)
            }
            ExprKind::Await(value) => {
                let ty = self.ty(module, value.span, substitutions);
                if matches!(&ty, Type::Named { name, .. } if name == crate::stdlib::FOREIGN_ASYNC_TYPE)
                {
                    return self.await_foreign(module, value, environment, substitutions);
                }
                let value = self.expression(module, value, environment, substitutions)?;
                let value = if matches!(ty, Type::Named { name, .. } if name == crate::stdlib::IO_TYPE)
                {
                    format!("__arem::run({value})")
                } else {
                    value
                };
                Ok(format!(
                    "{{ let __pending = {value}; __arem_future::into_future(__pending).await }}"
                ))
            }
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
                    "{}{}({value}).{}",
                    if borrowed { "&" } else { "" },
                    if recursive { "*" } else { "" },
                    self.field_member(&nominal, field)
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
                if let Some(call) =
                    self.known_application(module, expression, environment, substitutions, tail)?
                {
                    return Ok(call);
                }
                // Declare an owned temporary before the callable, but evaluate
                // it afterwards. Typed callable lifetimes may mention their
                // argument, so the referent must outlive the callable's drop.
                // Named/field places must remain borrows, never hidden moves.
                let borrowed_temporary = borrowed_application_operand(argument);
                let reusable = matches!(
                    self.ty(module, function.span, substitutions),
                    Type::Function(..)
                );
                let static_callable = function.value_path().is_some_and(|path| {
                    matches!(
                        environment.get(&path.join(".")),
                        Some(Symbol::Template(_) | Symbol::Foreign(_) | Symbol::Constructor(..))
                    )
                });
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
                if static_callable
                    && argument.contains(".await")
                    && crate::codegen::rust_identifiers(&argument).contains("await")
                {
                    // Materializing this callable is pure. Keep its ordinary
                    // (possibly non-Send) box out of the suspended state.
                    let value = self.fresh();
                    return Ok(format!(
                        "{{ let {value} = {argument}; let {temporary} = {function}; {temporary}({value}) }}"
                    ));
                }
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
            ExprKind::Let { bindings, body } => {
                if bindings.len() > 1 {
                    // Mutual recursion: siblings lower to functions in
                    // the shared definition pool and call one another by name;
                    // only the body runs here.
                    let functions =
                        self.mutual_recursion(module, bindings, environment, substitutions)?;
                    let mut local = environment.clone();
                    for (binding, function) in bindings.iter().zip(functions) {
                        local.insert(binding.name.clone(), Symbol::Recursive(function));
                    }
                    let body =
                        self.expression_with(module, body, &local, substitutions, run_action)?;
                    return Ok(format!("{{ {body} }}"));
                }
                let binding = &bindings[0];
                let mut statements = String::new();
                let symbol = if let Some(symbol) = self.inline_io_binding(
                    module,
                    binding,
                    body,
                    environment,
                    substitutions,
                    &mut statements,
                )? {
                    symbol
                } else if let Some(symbol) = self.pointer_binding(
                    module,
                    binding,
                    body,
                    environment,
                    substitutions,
                    &mut statements,
                )? {
                    symbol
                } else if let Some(symbol) = self.inline_partial(
                    module,
                    binding,
                    body,
                    environment,
                    substitutions,
                    &mut statements,
                )? {
                    symbol
                } else {
                    self.binding(module, binding, environment, substitutions, &mut statements)?
                };
                let mut local = environment.clone();
                local.insert(binding.name.clone(), symbol);
                // A value that needs dropping must stay live across an ordinary call.
                let tail = tail.filter(|_| {
                    let ty = &self.checked.modules[module].binding_types[&binding.span];
                    recursion::tail_scalar(&substitute(ty, substitutions))
                });
                let body = self.expression_in_position(
                    module,
                    body,
                    &local,
                    substitutions,
                    run_action,
                    tail,
                )?;
                Ok(format!("{{ {statements} {body} }}"))
            }
            ExprKind::LetBind {
                parameter,
                action,
                body,
                ..
            } => {
                let io_bind = match io_position {
                    IoPosition::Boxed => "bind_run",
                    IoPosition::Inline => "bind_inline",
                    IoPosition::Run => "then_run",
                };
                let run_if_needed = |action: String| {
                    if run_action {
                        format!("__arem::run({action})")
                    } else {
                        action
                    }
                };
                let dispatch = &self.checked.modules[module].bind_methods[&span];
                if let crate::infer::BindTarget::Nested { io_depth, branches } = dispatch {
                    let action = if *io_depth > 0 {
                        self.io_action_expression(module, action, environment, substitutions)?
                    } else {
                        self.expression(module, action, environment, substitutions)?
                    };
                    let output = self.ty(module, body.span, substitutions);
                    let returned = if *io_depth == 0 {
                        output
                    } else {
                        let Type::Named { arguments, .. } = output else {
                            unreachable!("checked IO continuation");
                        };
                        arguments.into_iter().next().unwrap()
                    };
                    let ty = Type::once(self.ty(module, parameter.span, substitutions), returned);
                    let continuation = self.closure_with(
                        module,
                        std::slice::from_ref(parameter),
                        body,
                        environment,
                        substitutions,
                        &ty,
                        if *io_depth == 0 {
                            ClosureMode::Inline
                        } else {
                            ClosureMode::InlineAction
                        },
                    )?;
                    let option = if branches.contains(&crate::infer::BindBranch::Option) {
                        format!("__AremType{}", self.type_index(crate::stdlib::OPTION_TYPE))
                    } else {
                        String::new()
                    };
                    let pending = self.fresh();
                    let value = self.fresh();
                    // The bind runs the first IO layer; the others are still pending.
                    let source = (1..*io_depth).fold(pending.clone(), |source, _| {
                        format!("__arem::run({source})")
                    });
                    let body = crate::codegen::nested_bind_match(
                        &source,
                        &value,
                        &format!("({continuation})({value})"),
                        branches,
                        &option,
                    );
                    return Ok(if *io_depth == 0 {
                        run_if_needed(format!("{{ let {pending} = {action}; {body} }}"))
                    } else {
                        format!("__arem::{io_bind}({action}, move |{pending}| {{ {body} }})")
                    });
                }
                let action_ty = self.ty(module, action.span, substitutions);
                let method = self.bind_method(module, span, &action_ty)?;
                if matches!(&action_ty, Type::Named { name, .. } if name == crate::stdlib::IO_TYPE)
                    && self.is_core_io(&method.module)
                {
                    let action =
                        self.io_action_expression(module, action, environment, substitutions)?;
                    let Type::Named {
                        arguments: output, ..
                    } = self.ty(module, body.span, substitutions)
                    else {
                        unreachable!("checked IO bind continuation")
                    };
                    let continuation_ty = Type::once(
                        self.ty(module, parameter.span, substitutions),
                        output[0].clone(),
                    );
                    let continuation = self.closure_with(
                        module,
                        std::slice::from_ref(parameter),
                        body,
                        environment,
                        substitutions,
                        &continuation_ty,
                        ClosureMode::InlineAction,
                    )?;
                    return Ok(format!("__arem::{io_bind}({action}, {continuation})"));
                }
                let continuation_ty = Type::once(
                    self.ty(module, parameter.span, substitutions),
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
                Ok(run_if_needed(format!(
                    "{{ let {function} = {bind}; let {partial} = {function}({action}); {partial}({continuation}) }}"
                )))
            }
            ExprKind::Match { value, arms } => self.match_expression(
                module,
                value,
                arms,
                environment,
                substitutions,
                run_action,
                tail,
            ),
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
                    module,
                    value,
                    std::slice::from_ref(&arm),
                    environment,
                    substitutions,
                    run_action,
                    tail,
                )
            }
            ExprKind::If {
                condition,
                then_branch,
                else_branch,
            } => {
                let condition = self.expression(module, condition, environment, substitutions)?;
                let yes = self.expression_in_position(
                    module,
                    then_branch,
                    environment,
                    substitutions,
                    run_action,
                    tail.as_deref_mut(),
                )?;
                let no = self.expression_in_position(
                    module,
                    else_branch,
                    environment,
                    substitutions,
                    run_action,
                    tail,
                )?;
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
                if let Some((rust, pure, arguments)) =
                    self.macro_invocation(environment, expression)
                {
                    let (statements, expansion) =
                        crate::codegen::rust_macro_call(&rust, arguments, |argument| {
                            self.expression(module, argument, environment, substitutions)
                        })?;
                    let expansion = if self.checked.modules[module].within_unsafe(span) {
                        crate::codegen::rust_unsafe_block(&expansion)
                    } else {
                        expansion
                    };
                    let expansion = if pure {
                        expansion
                    } else {
                        let ty = self.ty(module, span, substitutions);
                        let native = self.native(module, span, &ty)?;
                        format!(
                            "{{ let __action: {native} = __arem::IO(::alloc::boxed::Box::new(move |()| {{ {expansion} }})); __action }}"
                        )
                    };
                    let expansion = if run_action {
                        format!("__arem::run({expansion})")
                    } else {
                        expansion
                    };
                    return Ok(format!("{{ {statements}{expansion} }}"));
                }
                self.expression_in_position(
                    module,
                    expression,
                    environment,
                    substitutions,
                    run_action,
                    tail,
                )
            }
        }
    }

    /// If the expression is an application chain headed by a declared foreign
    /// macro, return its purity and the arguments in source order. Zero-argument
    /// invocations appear as a bare macro name.
    fn macro_invocation<'a>(
        &self,
        environment: &Environment,
        expression: &'a Expr,
    ) -> Option<(String, bool, Vec<&'a Expr>)> {
        let mut head: &'a Expr = expression;
        let mut arguments = Vec::new();
        loop {
            match &head.kind {
                ExprKind::Apply { function, argument } => {
                    arguments.push(argument.as_ref());
                    head = function.as_ref();
                }
                ExprKind::Name(path) => {
                    let symbol = environment.get(&path.join("."))?;
                    let Symbol::Macro { rust, pure } = symbol else {
                        return None;
                    };
                    return Some((rust.clone(), *pure, arguments.into_iter().rev().collect()));
                }
                _ => return None,
            }
        }
    }
}
