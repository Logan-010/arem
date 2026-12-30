//! Expression checking: applications, lambdas, matches, and operators.

use super::*;

impl Inferencer {
    pub(super) fn sync_expression(
        &mut self,
        environment: &Environment,
        expression: &Expr,
        annotations: &mut AnnotationVariables,
        expected: Option<&Type>,
    ) -> Result<Type, Diagnostic> {
        let old = std::mem::replace(&mut self.in_async, false);
        let checked = match expected {
            Some(expected) => {
                self.expression_expected(environment, expression, annotations, expected)
            }
            None => self.expression(environment, expression, annotations),
        };
        self.in_async = old;
        checked
    }

    pub(super) fn expression(
        &mut self,
        environment: &Environment,
        expression: &Expr,
        annotations: &mut AnnotationVariables,
    ) -> Result<Type, Diagnostic> {
        self.expression_in_context(environment, expression, annotations, None)
    }

    pub(super) fn expression_expected(
        &mut self,
        environment: &Environment,
        expression: &Expr,
        annotations: &mut AnnotationVariables,
        expected: &Type,
    ) -> Result<Type, Diagnostic> {
        // Context guides inference, but never coerces reusable/consuming callables
        // or replaces the final equality check (including for leaf expressions).
        let ty =
            self.expression_in_context(environment, expression, annotations, Some(expected))?;
        self.unify(&ty, expected, expression.span)?;
        let ty = self.resolve(&ty);
        self.expression_types.insert(expression.span, ty.clone());
        Ok(ty)
    }

    pub(super) fn expression_in_context(
        &mut self,
        environment: &Environment,
        expression: &Expr,
        annotations: &mut AnnotationVariables,
        expected: Option<&Type>,
    ) -> Result<Type, Diagnostic> {
        let span = expression.span;
        let ty = match &expression.kind {
            ExprKind::Tuple(elements) => {
                let arguments = elements.iter().map(|_| self.fresh()).collect::<Vec<_>>();
                let tuple = Type::Named {
                    name: "@tuple".into(),
                    arguments: arguments.clone(),
                };
                if let Some(expected) = expected {
                    self.unify(expected, &tuple, span)?;
                }
                for (element, ty) in elements.iter().zip(&arguments) {
                    self.expression_expected(environment, element, annotations, ty)?;
                }
                Ok(self.resolve(&tuple))
            }
            ExprKind::Number(literal) => self.numeric_literal(literal, span),
            ExprKind::String(_) => Ok(Type::named("Str")),
            ExprKind::Character(_) => Ok(Type::named("Char")),
            ExprKind::Boolean(_) => Ok(Type::named("Bool")),
            ExprKind::Unit => Ok(Type::named("Unit")),
            ExprKind::Async(body) => {
                let old = std::mem::replace(&mut self.in_async, true);
                let output = self.expression(environment, body, annotations);
                self.in_async = old;
                let output = output?;
                let mut used = BTreeSet::new();
                crate::syntax::free_names(body, &|name| environment.contains_key(name), &mut used);
                let mut variables = BTreeSet::new();
                self.resolve(&output).free_variables(&mut variables);
                let mut captures = BTreeMap::new();
                for name in used {
                    if let Some(scheme) = environment.get(&name) {
                        let mut free = BTreeSet::new();
                        self.resolve(&scheme.ty).free_variables(&mut free);
                        variables.extend(free.difference(&scheme.variables).copied());
                        captures.insert(name, scheme.ty.clone());
                    }
                }
                self.async_captures.insert(span, captures);
                let Type::Variable(id) = self.fresh() else {
                    unreachable!()
                };
                let operation = Type::Named {
                    name: format!("@async:{id}"),
                    arguments: variables.into_iter().map(Type::Variable).collect(),
                };
                Ok(Type::Named {
                    name: crate::stdlib::FUTURE_TYPE.into(),
                    arguments: vec![output, operation],
                })
            }
            ExprKind::Unsafe(body) => {
                self.unsafe_scopes.insert(body.span);
                self.expression_in_context(environment, body, annotations, expected)
            }
            ExprKind::Await(operand) => {
                if !self.in_async {
                    return Err(self.error(span, "`await` is only allowed inside an async body"));
                }
                let ty = self.expression(environment, operand, annotations)?;
                let ty = self.resolve(&ty);
                if let Type::Named { name, arguments } = &ty
                    && name == crate::stdlib::FOREIGN_ASYNC_TYPE
                {
                    self.expression_types.insert(span, arguments[0].clone());
                    return Ok(arguments[0].clone());
                }
                let future = match &ty {
                    Type::Named { name, arguments } if name == crate::stdlib::IO_TYPE => {
                        &arguments[0]
                    }
                    _ => &ty,
                };
                let output = self.fresh();
                let operation = self.fresh();
                self.unify(
                    future,
                    &Type::Named {
                        name: crate::stdlib::FUTURE_TYPE.into(),
                        arguments: vec![output.clone(), operation],
                    },
                    operand.span,
                )?;
                Ok(self.resolve(&output))
            }
            ExprKind::Record { base, fields } => self.record_expression(
                environment,
                base.as_deref(),
                fields,
                annotations,
                expected,
                span,
            ),
            ExprKind::Field { value, name } => {
                if self.at_completion(span, name) {
                    return self.complete_field(environment, expression, value, annotations);
                }
                if let Some(path) = expression.value_path()
                    && (environment.contains_key(&path.join("."))
                        || path.split_last().is_some_and(|(_, prefix)| {
                            self.trait_scope.contains_key(&prefix.join("."))
                        }))
                {
                    return self.expression(
                        environment,
                        &Expr {
                            kind: ExprKind::Name(path),
                            span,
                        },
                        annotations,
                    );
                }
                let ty = self.expression(environment, value, annotations)?;
                self.record_field(&ty, name, span)
            }
            ExprKind::Name(path) => {
                if path
                    .last()
                    .is_some_and(|name| self.at_completion(span, name))
                {
                    return self.complete_value(environment, path, span);
                }
                let name = path.join(".");
                if self.macros.contains_key(&name) {
                    return Err(self.error(
                        span,
                        "foreign macro invocations require an explicit type annotation; annotate the macro application",
                    ));
                }
                if let Some(scheme) = environment.get(&name) {
                    Ok(self.instantiate_at(scheme, Some(span)))
                } else {
                    self.trait_method(path, span)
                }
            }
            ExprKind::Apply { function, argument } => {
                let function_type = self.expression(environment, function, annotations)?;
                let argument_type = self.fresh();
                let result = expected.cloned().unwrap_or_else(|| self.fresh());
                let callable = if matches!(self.resolve(&function_type), Type::Named { name, .. } if name == "FnOnce")
                {
                    Type::once(argument_type.clone(), result.clone())
                } else {
                    Type::function(argument_type.clone(), result.clone())
                };
                self.unify(&function_type, &callable, span)?;
                self.expression_expected(environment, argument, annotations, &argument_type)?;
                Ok(self.resolve(&result))
            }
            ExprKind::Function {
                parameters,
                body,
                once,
            } => {
                let mut local = environment.clone();
                let parameters =
                    self.parameter_types(environment, &mut local, parameters, annotations)?;
                if let Some(expected) = expected.map(|ty| self.resolve(ty))
                    && let Some(output) = expected.worker_result()
                {
                    let [parameter] = parameters.as_slice() else {
                        return Err(self.error(span, "a Worker needs one Unit parameter"));
                    };
                    if !once {
                        return Err(self.error(span, "use `fun once` to construct a Worker"));
                    }
                    self.unify(parameter, &Type::named("Unit"), span)?;
                    let action = Type::Named {
                        name: crate::stdlib::IO_TYPE.into(),
                        arguments: vec![output.clone()],
                    };
                    self.sync_expression(&local, body, annotations, Some(&action))?;
                    return Ok(expected);
                }
                let result = self.fresh();
                let mut ty = result.clone();
                for parameter in parameters.into_iter().rev() {
                    ty = if *once {
                        Type::Named {
                            name: "FnOnce".into(),
                            arguments: vec![parameter, ty],
                        }
                    } else {
                        Type::function(parameter, ty)
                    };
                }
                if let Some(expected) = expected {
                    self.unify(&ty, expected, span)?;
                }
                self.sync_expression(&local, body, annotations, Some(&result))?;
                Ok(ty)
            }
            ExprKind::Let { bindings, body } => {
                // A local `let rec` group is checked against one shared
                // environment so members may reference one another; all
                // members then join the local scope together.
                self.binding_group(environment, bindings)?;
                let mut local = environment.clone();
                let mut selected = Vec::new();
                for binding in bindings {
                    let ty = self.binding_types[&binding.span].clone();
                    let runtime_selected = self.runtime_selected_value_binding(binding, &ty);
                    let scheme =
                        self.generalize_binding(environment, &ty, binding, runtime_selected);
                    if runtime_selected {
                        selected.push((binding.span, ty));
                    }
                    local.insert(binding.name.clone(), scheme);
                }
                let result = self.expression_in_context(&local, body, annotations, expected)?;
                // A runtime-selected callable is one boxed value with one
                // storage type. If its type variables survived its uses, the
                // selection is unconstrained and cannot be emitted.
                for (span, ty) in selected {
                    let mut variables = BTreeSet::new();
                    self.resolve(&ty).free_variables(&mut variables);
                    if !variables.is_empty() {
                        return Err(self.error(
                            span,
                            "runtime-selected local callables must have one concrete type; annotate the binding with a concrete callable type",
                        ));
                    }
                }
                Ok(result)
            }
            ExprKind::LetPattern {
                pattern,
                value,
                body,
            } => {
                // Destructuring binds names monomorphically (like parameters
                // and `let*`), not through the generalized local binding.
                let value_ty = self.expression(environment, value, annotations)?;
                let mut local = environment.clone();
                let pattern_ty = self.parameter_types(
                    environment,
                    &mut local,
                    std::slice::from_ref(pattern),
                    annotations,
                )?;
                self.unify(&value_ty, &pattern_ty[0], pattern.span)?;
                self.expression_in_context(&local, body, annotations, expected)
            }
            ExprKind::LetBind {
                depth,
                parameter,
                action,
                body,
            } => {
                let input = self.expression(environment, action, annotations)?;
                let value = self.fresh();
                let mut local = environment.clone();
                let parameter_ty = self.parameter_types(
                    environment,
                    &mut local,
                    std::slice::from_ref(parameter),
                    annotations,
                )?;
                self.unify(&value, &parameter_ty[0], parameter.span)?;
                self.expression_types.insert(parameter.span, value.clone());
                let action_ty = self.resolve(&input);
                if *depth > 1 {
                    use crate::stdlib::{IO_TYPE, OPTION_TYPE, RESULT_TYPE};

                    let mut payload = &action_ty;
                    let mut io_depth = 0;
                    let mut branches = Vec::new();
                    let mut errors = Vec::new();
                    for _ in 0..*depth {
                        match payload {
                            Type::Named { name, arguments }
                                if name == IO_TYPE && branches.is_empty() =>
                            {
                                io_depth += 1;
                                payload = &arguments[0];
                            }
                            Type::Named { name, arguments } if name == RESULT_TYPE => {
                                branches.push(BindBranch::Result);
                                errors.push(arguments[1].clone());
                                payload = &arguments[0];
                            }
                            Type::Named { name, arguments } if name == OPTION_TYPE => {
                                branches.push(BindBranch::Option);
                                payload = &arguments[0];
                            }
                            other => {
                                return Err(self.error(action.span, format!(
                                    "nested let bind requires one known layer per star (IO layers first, then Result or Option); found {other}"
                                )));
                            }
                        }
                    }
                    self.unify(&value, payload, parameter.span)?;
                    let mut output = self.fresh();
                    for branch in branches.iter().rev() {
                        output = match branch {
                            BindBranch::Result => Type::Named {
                                name: RESULT_TYPE.into(),
                                arguments: vec![output, errors.pop().unwrap()],
                            },
                            BindBranch::Option => Type::Named {
                                name: OPTION_TYPE.into(),
                                arguments: vec![output],
                            },
                        };
                    }
                    if io_depth != 0 {
                        output = Type::Named {
                            name: IO_TYPE.into(),
                            arguments: vec![output],
                        };
                    }
                    if let Some(expected) = expected {
                        self.unify(&output, expected, span)?;
                    }
                    self.sync_expression(&local, body, annotations, Some(&output))?;
                    self.bind_methods
                        .insert(span, BindTarget::Nested { io_depth, branches });
                    let output = self.resolve(&output);
                    self.expression_types.insert(span, output.clone());
                    return Ok(output);
                }
                if let Some((action_self, input)) = monad_action_parts(&action_ty) {
                    let context = expected.map(|ty| self.resolve(ty));
                    let context = context.as_ref().and_then(monad_action_parts);
                    let target = if self.knows_monad_family(action_self)
                        || annotations
                            .values()
                            .any(|ty| self.resolve(ty) == *action_self)
                        || environment.values().any(|scheme| {
                            monad_action_parts(&self.resolve(&scheme.ty))
                                .is_some_and(|(target, _)| target == action_self)
                        }) {
                        action_self
                    } else if let Some((target, _)) = context
                        && self.knows_monad_family(target)
                    {
                        target
                    } else {
                        return Err(self.error(
                            span,
                            "ambiguous generic let*: annotate the input as Monad.Action with a known family or declare an explicit Monad bound",
                        ));
                    };
                    if !self.knows_monad_family(target) {
                        self.inferred_monad_targets.push(target.clone());
                    }
                    self.obligations.push(traits::Obligation {
                        predicate: Predicate {
                            trait_name: "Core.Monad.Monad".into(),
                            self_type: target.clone(),
                            arguments: Vec::new(),
                            associated: BTreeMap::new(),
                        },
                        span,
                    });
                    let action_family = |payload: &Type| Type::Named {
                        name: traits::projection_name("Core.Monad.Monad", "Action"),
                        arguments: vec![target.clone(), payload.clone()],
                    };
                    self.unify(&value, input, parameter.span)?;
                    self.unify(&action_ty, &action_family(input), action.span)?;
                    let result_context = context.map(|(_, output)| action_family(output));
                    let body_type =
                        self.sync_expression(&local, body, annotations, result_context.as_ref())?;
                    let body_type = self.resolve(&body_type);
                    let Some((_, output)) =
                        monad_action_parts(result_context.as_ref().unwrap_or(&body_type))
                    else {
                        return Err(self.error(
                            body.span,
                            "generic let* continuation must return a Monad.Action",
                        ));
                    };
                    let result = action_family(output);
                    self.unify(&body_type, &result, body.span)?;
                    self.bind_methods.insert(span, BindTarget::Generic);
                    self.expression_types.insert(span, result.clone());
                    return Ok(result);
                }
                let result = self.sync_expression(&local, body, annotations, None)?;
                let output = self.fresh();
                let instance = self.select_monad(&action_ty, &result, span)?;
                let arity = self.types[&instance.target].parameters.len();
                let mut arguments = (0..arity).map(|_| self.fresh()).collect::<Vec<_>>();
                arguments[instance.payload_index] = value.clone();
                let action_type = Type::Named {
                    name: instance.target.clone(),
                    arguments: arguments.clone(),
                };
                arguments[instance.payload_index] = output;
                let result_type = Type::Named {
                    name: instance.target.clone(),
                    arguments,
                };
                self.unify(&action_ty, &action_type, action.span)?;
                self.unify(&result, &result_type, body.span)?;
                let method = self.instantiate(&Scheme {
                    variables: instance.variables,
                    ty: instance.bind_type,
                    constructor: None,
                    predicates: Vec::new(),
                    definition: None,
                });
                let expected = Type::function(
                    action_type,
                    Type::once(Type::once(value, result_type.clone()), result_type),
                );
                self.unify(&method, &expected, span)?;
                self.bind_methods.insert(
                    span,
                    BindTarget::Concrete(instance.bind, instance.payload_index),
                );
                Ok(self.resolve(&result))
            }
            ExprKind::Match { value, arms } => {
                self.match_expression(environment, value, arms, annotations, span, expected)
            }
            ExprKind::If {
                condition,
                then_branch,
                else_branch,
            } => {
                let condition_type = self.expression(environment, condition, annotations)?;
                self.unify(&condition_type, &Type::named("Bool"), condition.span)?;
                let result = expected.cloned().unwrap_or_else(|| self.fresh());
                let then_type =
                    self.expression_expected(environment, then_branch, annotations, &result)?;
                self.expression_expected(environment, else_branch, annotations, &result)?;
                Ok(self.resolve(&then_type))
            }
            ExprKind::Unary { operator, operand } => {
                if operator == "&" {
                    let inner = self.expression(environment, operand, annotations)?;
                    return Ok({
                        let ty = Type::Named {
                            name: "@ref".into(),
                            arguments: vec![inner],
                        };
                        self.expression_types.insert(span, ty.clone());
                        ty
                    });
                }
                if operator == "*" {
                    let operand_type = self.expression(environment, operand, annotations)?;
                    let inner = self.fresh();
                    self.unify(
                        &operand_type,
                        &Type::Named {
                            name: "@ref".into(),
                            arguments: vec![inner.clone()],
                        },
                        span,
                    )?;
                    let ty = self.resolve(&inner);
                    self.expression_types.insert(span, ty.clone());
                    return Ok(ty);
                }
                if operator != "+" && operator != "-" {
                    return Err(
                        self.error(span, format!("unsupported unary operator `{operator}`"))
                    );
                }
                let ty = self.expression(environment, operand, annotations)?;
                if operator == "-" {
                    let ty = self.operator_type(operator, ty, None, span)?;
                    self.expression_types.insert(span, ty.clone());
                    return Ok(ty);
                }
                self.restrict_numeric(&ty, crate::numeric::NUMBERS, operand.span)?;
                Ok(self.resolve(&ty))
            }
            ExprKind::Binary {
                operator,
                left,
                right,
            } => {
                let boolean = match operator.as_str() {
                    "+" | "-" | "*" | "/" | "=" | "<>" | "<" | ">" | "<=" | ">=" => false,
                    "&&" | "||" => true,
                    _ => {
                        return Err(
                            self.error(span, format!("unsupported binary operator `{operator}`"))
                        );
                    }
                };
                let left_type = self.expression(environment, left, annotations)?;
                let right_type = self.expression(environment, right, annotations)?;
                if boolean {
                    self.unify(&left_type, &Type::named("Bool"), left.span)?;
                    self.unify(&right_type, &Type::named("Bool"), right.span)?;
                } else {
                    let ty = self.operator_type(operator, left_type, Some(right_type), span)?;
                    self.expression_types.insert(span, ty.clone());
                    return Ok(ty);
                }
                Ok(Type::named("Bool"))
            }
            ExprKind::Annotated {
                expression,
                annotation,
            } => {
                let annotation_type = self.annotation(annotation, annotations)?;
                if let Some((pure, arguments)) = self.macro_invocation(expression)? {
                    let invocation_type = if pure {
                        annotation_type.clone()
                    } else {
                        Type::Named {
                            name: crate::stdlib::IO_TYPE.into(),
                            arguments: vec![annotation_type.clone()],
                        }
                    };
                    if let Some(expected) = expected {
                        self.unify(&invocation_type, expected, annotation.span)?;
                    }
                    // The annotation is the contract: arguments are evaluated
                    // strictly, exactly once, and passed to the expansion.
                    for argument in arguments {
                        self.expression(environment, argument, annotations)?;
                    }
                    if pure
                        && matches!(
                            self.resolve(&annotation_type),
                            Type::Named {
                                name,
                                arguments
                            } if name == "Core.IO.IO" && arguments.len() == 1
                        )
                    {
                        return Err(self.error(
                            annotation.span,
                            "pure foreign macros must not produce a Core.IO.IO action; remove `pure` for deferred execution",
                        ));
                    }
                    Ok(invocation_type)
                } else {
                    if let Some(expected) = expected {
                        self.unify(&annotation_type, expected, annotation.span)?;
                    }
                    self.expression_expected(environment, expression, annotations, &annotation_type)
                }
            }
        }?;
        self.expression_types.insert(span, ty.clone());
        Ok(ty)
    }

    /// If the expression is an application chain headed by a declared foreign
    /// macro, return its purity flag and the arguments in source order.
    /// Zero-argument invocations appear as a bare macro name.
    fn macro_invocation<'a>(
        &mut self,
        expression: &'a Expr,
    ) -> Result<Option<(bool, Vec<&'a Expr>)>, Diagnostic> {
        let mut head: &'a Expr = expression;
        let mut arguments = Vec::new();
        loop {
            match &head.kind {
                ExprKind::Apply { function, argument } => {
                    arguments.push(argument.as_ref());
                    head = function.as_ref();
                }
                ExprKind::Name(path) => {
                    let name = path.join(".");
                    return match self.macros.get(&name) {
                        Some(pure) => Ok(Some((*pure, arguments.into_iter().rev().collect()))),
                        None => Ok(None),
                    };
                }
                _ => return Ok(None),
            }
        }
    }
}
