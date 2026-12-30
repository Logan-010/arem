//! Native functions tie recursive references without Rc cycles, mutable
//! cells, erased values, or executing a source function during specialization.
//!
//! A single `let rec` and a `let rec ... and ...` group both lower to free
//! functions that receive their free values as parameters. A group
//! shares one capture set across all members so that sibling calls pass the
//! same values through, while each member's body sees the whole group in scope
//! and resolves siblings (and itself) to their native functions.

use super::*;
use bindings::SymbolMode;

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct SpecializationKey {
    pub(super) module: PathBuf,
    pub(super) span: Span,
    pub(super) ty: Type,
    pub(super) substitutions: Substitutions,
    pub(super) captures: BTreeMap<String, Type>,
}

pub(super) struct RecursiveFunction {
    name: String,
    pub ty: Type,
    pub captures: BTreeMap<String, Type>,
    once: bool,
    pub(super) arity: usize,
}

pub(super) struct RecursiveArgument {
    code: String,
    borrowed_temporary: bool,
}

pub(super) struct TailLoop<'a> {
    targets: TailTargets<'a>,
    state: &'a str,
    used: bool,
}

enum TailTargets<'a> {
    Single(&'a RecursiveFunction),
    Group {
        tag: &'a str,
        members: &'a [Rc<RecursiveFunction>],
    },
}

impl TailTargets<'_> {
    fn member(&self, callee: &RecursiveFunction) -> Option<usize> {
        match self {
            Self::Single(function) => std::ptr::eq(*function, callee).then_some(0),
            Self::Group { members, .. } => members
                .iter()
                .position(|member| std::ptr::eq(member.as_ref(), callee)),
        }
    }
}

/// Loop-carried values must be dropless and cannot borrow an iteration's locals.
pub(super) fn tail_scalar(ty: &Type) -> bool {
    match ty {
        Type::Named { name, arguments } if name == "@tuple" => arguments.iter().all(tail_scalar),
        Type::Named { name, .. } if name != "@ref" => Generator::native_copy(ty),
        _ => false,
    }
}

pub(super) fn declared_stages(binding: &Binding) -> (&[Pattern], &Expr) {
    let stages = source_stages(binding);
    if binding.parameters.is_empty() && stages.0.len() <= 1 {
        (&binding.parameters, &binding.value)
    } else {
        stages
    }
}

impl RecursiveFunction {
    fn capture_arguments(&self, generator: &Generator<'_>) -> Vec<String> {
        self.captures
            .iter()
            .map(|(name, ty)| {
                let place = generator.value_place(name);
                if self.once || Generator::native_copy(ty) {
                    place
                } else {
                    format!("&({place})")
                }
            })
            .collect()
    }

    pub(super) fn render(
        &self,
        generator: &mut Generator<'_>,
        module: &PathBuf,
        span: Span,
        mode: SymbolMode<'_>,
    ) -> Result<String, ProjectError> {
        let mut captures = self.capture_arguments(generator);
        let name = &self.name;
        if matches!(mode, SymbolMode::Inline) {
            debug_assert!(self.arity > 1);
            return Ok(format!("{name}({})", captures.join(", ")));
        }
        if let SymbolMode::Applied(arguments) = mode {
            debug_assert_eq!(self.arity, arguments.len());
            if self.arity == 1 {
                captures.push(arguments[0].code.clone());
                return Ok(format!("{name}({})", captures.join(", ")));
            }
            let mut stage = format!("{name}({})", captures.join(", "));
            let mut ty = &self.ty;
            // Keep each concrete stage call before the next argument. The
            // block keeps argument temporaries scoped to that stage.
            for argument in arguments {
                let (_, rest, once) = ty.callable_parts().expect("checked curry stage");
                ty = rest;
                stage = generator.apply_inline_stage(
                    &stage,
                    &argument.code,
                    once,
                    argument.borrowed_temporary,
                );
            }
            return Ok(stage);
        }
        if self.arity == 0 {
            return Ok(format!("{name}({})", captures.join(", ")));
        }
        if self.arity > 1 {
            let factory = format!("{name}({})", captures.join(", "));
            return generator.box_recursive_stages(module, span, &self.ty, self.arity, factory);
        }
        // Capture the same values at the same point as the factory would.
        let native = generator.native(module, span, &self.ty)?;
        let mut bindings = String::new();
        for capture in &mut captures {
            let alias = generator.fresh();
            bindings.push_str(&format!("let {alias} = {capture};"));
            *capture = alias;
        }
        captures.push("__arg".into());
        Ok(format!(
            "{{ {bindings} let __closure: {native} = ::alloc::boxed::Box::new(move |__arg| {name}({})); __closure }}",
            captures.join(", ")
        ))
    }
}

impl Generator<'_> {
    fn tail_argument(&self, module: &PathBuf, expr: &Expr, substitutions: &Substitutions) -> bool {
        // A scalar result alone does not rule out owned temporaries (e.g.
        // `(make ()).field`) that would otherwise drop after the call returns.
        if !tail_scalar(&self.ty(module, expr.span, substitutions)) {
            return false;
        }
        let eligible = |expr| self.tail_argument(module, expr, substitutions);
        match &expr.kind {
            ExprKind::Name(_)
            | ExprKind::Number(_)
            | ExprKind::String(_)
            | ExprKind::Character(_)
            | ExprKind::Boolean(_)
            | ExprKind::Unit => true,
            // A local block drops its temporaries before yielding its scalar result.
            ExprKind::Let { .. } => true,
            ExprKind::Tuple(elements) => elements.iter().all(eligible),
            ExprKind::Unary { operand, .. } => eligible(operand),
            ExprKind::Binary { left, right, .. } => eligible(left) && eligible(right),
            _ => false,
        }
    }

    pub(super) fn known_application(
        &mut self,
        module: &PathBuf,
        expression: &Expr,
        environment: &Environment,
        substitutions: &Substitutions,
        tail: Option<&mut TailLoop<'_>>,
    ) -> Result<Option<String>, ProjectError> {
        let (callee, arguments) = partials::application_spine(expression);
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
        let arity = match symbol {
            Symbol::InlineCallable(_) | Symbol::InlineCallback(_) => {
                return self
                    .inline_callable_application(module, expression, environment, substitutions)
                    .map(Some);
            }
            Symbol::Recursive(function) => function.arity,
            Symbol::Template(definition) if definition.binding.recursive => {
                declared_stages(&definition.binding).0.len()
            }
            Symbol::Template(_)
                if arguments.len() == 1
                    && self.core_io_function(symbol) == Some("unsafe_perform_io") =>
            {
                let action = arguments[0];
                if matches!(action.kind, ExprKind::LetBind { .. }) {
                    return self
                        .expression_with(module, action, environment, substitutions, true)
                        .map(Some);
                }
                let action =
                    self.io_action_expression(module, action, environment, substitutions)?;
                return Ok(Some(format!("__arem::run({action})")));
            }
            Symbol::Template(_) => {
                if let Some(call) = self.apply_pointer_return(
                    module,
                    callee,
                    &arguments,
                    environment,
                    substitutions,
                    symbol,
                )? {
                    return Ok(Some(call));
                }
                if arguments.len() == 3
                    && let Some(name) = self.composition_name(symbol)
                    && let Some(call) = self.inline_composition(
                        module,
                        callee,
                        &arguments,
                        environment,
                        substitutions,
                        name,
                    )?
                {
                    return Ok(Some(call));
                }
                return self.higher_order_application(
                    module,
                    callee,
                    &arguments,
                    environment,
                    substitutions,
                    symbol,
                );
            }
            _ => return Ok(None),
        };
        if arity != arguments.len() {
            return Ok(None);
        }
        let ty = self.ty(module, callee.span, substitutions);
        if let Some(tail) = tail
            && let Symbol::Recursive(function) = symbol
            && function.ty == ty
            && let Some(member) = tail.targets.member(function)
            && arguments
                .iter()
                .all(|argument| self.tail_argument(module, argument, substitutions))
        {
            let mut next = arguments
                .into_iter()
                .map(|argument| self.expression(module, argument, environment, substitutions))
                .collect::<Result<Vec<_>, _>>()?;
            let next = if arity == 1 {
                next.pop().expect("unary tail call")
            } else {
                // Evaluate left to right and keep the old tuple available to every argument.
                format!("({})", next.join(", "))
            };
            let next = match tail.targets {
                TailTargets::Single(_) => next,
                TailTargets::Group { tag, .. } => format!("{tag}::Member{member}({next})"),
            };
            tail.used = true;
            return Ok(Some(format!("{{ {} = {next}; continue; }}", tail.state)));
        }
        let arguments = arguments
            .into_iter()
            .map(|argument| {
                let operand = (arity > 1)
                    .then(|| expressions::borrowed_application_operand(argument))
                    .flatten();
                Ok(RecursiveArgument {
                    code: self.expression(
                        module,
                        operand.unwrap_or(argument),
                        environment,
                        substitutions,
                    )?,
                    borrowed_temporary: operand.is_some(),
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        self.symbol_in_mode(
            module,
            callee.span,
            symbol,
            &ty,
            SymbolMode::Applied(&arguments),
        )
        .map(Some)
    }

    fn box_recursive_stages(
        &mut self,
        module: &PathBuf,
        span: Span,
        ty: &Type,
        remaining: usize,
        stage: String,
    ) -> Result<String, ProjectError> {
        if remaining == 0 {
            return Ok(stage);
        }
        let (_, result, once) = ty.callable_parts().expect("checked curry stage");
        let native = self.native(module, span, ty)?;
        let callable = self.fresh();
        let argument = self.fresh();
        let receiver = if once {
            callable.clone()
        } else {
            format!("&{callable}")
        };
        let call = format!("__arem::apply_inline({receiver}, {argument})");
        let body = self.box_recursive_stages(module, span, result, remaining - 1, call)?;
        Ok(format!(
            "{{ let {callable} = {stage}; let __closure: {native} = ::alloc::boxed::Box::new(move |{argument}| {body}); __closure }}"
        ))
    }

    fn recursive_stage_signature(
        &self,
        module: &PathBuf,
        span: Span,
        ty: &Type,
        remaining: usize,
    ) -> Result<String, ProjectError> {
        let (argument, result, once) = ty.callable_parts().expect("checked curry stage");
        let argument = self.native(module, span, argument)?;
        if remaining == 1 {
            let result = self.native(module, span, result)?;
            let callable = if once { "FnOnce" } else { "Fn" };
            return Ok(format!("{callable}({argument}) -> {result} + 'env"));
        }
        let next = self.recursive_stage_signature(module, span, result, remaining - 1)?;
        let callable = if once { "Consuming" } else { "Reusable" };
        Ok(format!(
            "__arem::__arem_callable_stages::{callable}<{argument}, Next: {next}> + 'env"
        ))
    }

    fn with_recursive_scope<T>(
        &mut self,
        function: &RecursiveFunction,
        render: impl FnOnce(&mut Self) -> Result<T, ProjectError>,
    ) -> Result<T, ProjectError> {
        // The function's signature is rendered in `'env`, so the lifetime
        // must be switched before the return type is computed.
        let saved_lifetime = std::mem::replace(&mut self.lifetime, "'env".into());
        let saved_names = std::mem::take(&mut self.named_lifetimes);
        let saved_aliases = self.value_aliases.clone();
        for name in function.captures.keys() {
            self.value_aliases.insert(
                name.clone(),
                if function.once || Generator::native_copy(&function.captures[name]) {
                    name.clone()
                } else {
                    format!("(*{name})")
                },
            );
        }
        let result = render(self);
        self.lifetime = saved_lifetime;
        self.named_lifetimes = saved_names;
        self.value_aliases = saved_aliases;
        result
    }

    fn recursive_capture_parameters(
        &self,
        module: &PathBuf,
        span: Span,
        function: &RecursiveFunction,
    ) -> Result<Vec<String>, ProjectError> {
        function
            .captures
            .iter()
            .map(|(name, ty)| {
                self.native(module, span, ty).map(|native| {
                    if function.once || Generator::native_copy(ty) {
                        format!("{name}: {native}")
                    } else {
                        format!("{name}: &'env {native}")
                    }
                })
            })
            .collect()
    }

    fn recursive_unary_body(
        &mut self,
        module: &PathBuf,
        binding: &Binding,
        substitutions: &Substitutions,
        environment: &Environment,
        runtime: &str,
        mut tail: Option<&mut TailLoop<'_>>,
    ) -> Result<String, ProjectError> {
        let parameter = &binding.parameters[0];
        let checked = self.checked.modules[module].checked_patterns[&parameter.span].clone();
        self.parameter_match(
            module,
            checked,
            runtime,
            environment,
            &binding.value,
            substitutions,
            |generator, local| {
                generator.expression_in_position(
                    module,
                    &binding.value,
                    local,
                    substitutions,
                    false,
                    tail.as_deref_mut(),
                )
            },
        )
    }

    fn curried_tail_inputs(
        &self,
        module: &PathBuf,
        binding: &Binding,
        parameters: &[Pattern],
        body: &Expr,
        mut ty: &Type,
    ) -> Option<Vec<String>> {
        if !referenced_names(body).contains(&binding.name) {
            return None;
        }
        let mut inputs = Vec::new();
        for parameter in parameters {
            let (argument, result, once) = ty.callable_parts()?;
            if once || !tail_scalar(argument) {
                return None;
            }
            let CheckedPattern::Binding { name, .. } =
                &self.checked.modules[module].checked_patterns[&parameter.span]
            else {
                return None;
            };
            if name == "_" || inputs.contains(name) {
                return None;
            }
            inputs.push(name.clone());
            ty = result;
        }
        Some(inputs)
    }

    pub(super) fn curried_tail_body(
        &mut self,
        module: &PathBuf,
        body: &Expr,
        environment: &Environment,
        substitutions: &Substitutions,
        function: &RecursiveFunction,
        inputs: &[String],
    ) -> Result<String, ProjectError> {
        let state = self.fresh();
        let mut tail = TailLoop {
            targets: TailTargets::Single(function),
            state: &state,
            used: false,
        };
        let body = self.expression_in_position(
            module,
            body,
            environment,
            substitutions,
            false,
            Some(&mut tail),
        )?;
        if !tail.used {
            return Ok(body);
        }
        let inputs = inputs
            .iter()
            .map(|input| match &environment[input] {
                Symbol::Value { name, .. } => name.as_str(),
                _ => unreachable!("checked curried loop parameter"),
            })
            .collect::<Vec<_>>()
            .join(", ");
        // Shadow the original stage arguments with this iteration's snapshot.
        Ok(format!(
            "{{ let mut {state} = ({inputs}); #[allow(unreachable_code)] loop {{ let ({inputs}) = {state}; break {{ {body} }} }} }}"
        ))
    }

    /// Emit a native unary function or a factory for a staged callable.
    fn emit_recursive(
        &mut self,
        module: &PathBuf,
        binding: &Binding,
        substitutions: &Substitutions,
        function: &RecursiveFunction,
        environment: &Environment,
    ) -> Result<String, ProjectError> {
        self.with_recursive_scope(function, |generator| {
            generator.emit_recursive_in_scope(module, binding, substitutions, function, environment)
        })
    }

    fn emit_recursive_in_scope(
        &mut self,
        module: &PathBuf,
        binding: &Binding,
        substitutions: &Substitutions,
        function: &RecursiveFunction,
        environment: &Environment,
    ) -> Result<String, ProjectError> {
        let span = binding.span;
        let mut parameters = self.recursive_capture_parameters(module, span, function)?;
        let (native, body) = if function.arity == 1 {
            let (argument, result, _) = function.ty.callable_parts().expect("checked recursion");
            let runtime = self.fresh();
            let mut tail = (!function.once && tail_scalar(argument)).then_some(TailLoop {
                targets: TailTargets::Single(function),
                state: &runtime,
                used: false,
            });
            let argument = self.native(module, binding.parameters[0].span, argument)?;
            let body = self.recursive_unary_body(
                module,
                binding,
                substitutions,
                environment,
                &runtime,
                tail.as_mut(),
            )?;
            let body = if tail.is_some_and(|tail| tail.used) {
                parameters.push(format!("mut {runtime}: {argument}"));
                format!("#[allow(unreachable_code)] loop {{ break {{ {body} }} }}")
            } else {
                parameters.push(format!("{runtime}: {argument}"));
                body
            };
            (self.native(module, span, result)?, body)
        } else if function.arity > 1 {
            let signature =
                self.recursive_stage_signature(module, span, &function.ty, function.arity)?;
            let (parameters, body) = declared_stages(binding);
            let inputs = self.curried_tail_inputs(module, binding, parameters, body, &function.ty);
            let mode = inputs
                .as_ref()
                .map_or(expressions::ClosureMode::Inline, |inputs| {
                    expressions::ClosureMode::InlineTail(function, inputs)
                });
            let body = self.closure_with(
                module,
                parameters,
                body,
                environment,
                substitutions,
                &function.ty,
                mode,
            )?;
            (format!("impl {signature}"), body)
        } else {
            let body = self.closure(
                module,
                &binding.parameters,
                &binding.value,
                environment,
                substitutions,
                &function.ty,
            )?;
            (self.native(module, span, &function.ty)?, body)
        };
        Ok(self.recursive_definition(module, span, &function.name, &parameters, &native, &body))
    }

    fn recursive_definition(
        &mut self,
        module: &Path,
        span: Span,
        name: &str,
        parameters: &[String],
        native: &str,
        body: &str,
    ) -> String {
        let code = format!(
            "#[allow(unconditional_recursion, unused_variables, unused_braces, unused_parens)]\nfn {}<'env>({}) -> {} {{ {} }}\n",
            name,
            parameters.join(", "),
            native,
            body
        );
        self.mark(module, span, code)
    }

    fn emit_mutual_loop(
        &mut self,
        module: &PathBuf,
        bindings: &[Binding],
        members: &[Rc<RecursiveFunction>],
        environment: &Environment,
        substitutions: &Substitutions,
    ) -> Result<Option<String>, ProjectError> {
        let first = &members[0];
        let Some((_, output, _)) = first.ty.callable_parts() else {
            return Ok(None);
        };
        if !members.iter().all(|member| {
            member.arity == 1
                && member
                    .ty
                    .callable_parts()
                    .is_some_and(|(argument, result, once)| {
                        !once && result == output && tail_scalar(argument)
                    })
        }) {
            return Ok(None);
        }
        self.with_recursive_scope(first, |generator| {
            let span = bindings[0].span;
            let output = generator.native(module, span, output)?;
            let captures = generator.recursive_capture_parameters(module, span, first)?;
            let dispatcher = format!("__arem_dispatch_{}", generator.next);
            let tag = format!("__AremTailState{}", generator.next);
            let state = generator.fresh();
            let mut tail = TailLoop {
                targets: TailTargets::Group { tag: &tag, members },
                state: &state,
                used: false,
            };
            let mut bodies = Vec::new();
            for (binding, member) in bindings.iter().zip(members) {
                let (argument, _, _) = member.ty.callable_parts().expect("checked unary member");
                let argument = generator.native(module, binding.parameters[0].span, argument)?;
                let runtime = generator.fresh();
                let body = generator.recursive_unary_body(
                    module,
                    binding,
                    substitutions,
                    environment,
                    &runtime,
                    Some(&mut tail),
                )?;
                bodies.push((argument, runtime, body));
            }

            let mut definitions = String::new();
            let mut variants = String::new();
            let mut arms = String::new();
            for (index, ((binding, member), (argument, runtime, body))) in
                bindings.iter().zip(members).zip(bodies).enumerate()
            {
                let mut parameters = captures.clone();
                parameters.push(format!("{runtime}: {argument}"));
                let body = if tail.used {
                    let variant = format!("Member{index}");
                    variants.push_str(&format!("{variant}({argument}),"));
                    let arm = format!("{tag}::{variant}({runtime}) => {{ {body} }},");
                    arms.push_str(&generator.mark(module, binding.span, arm));
                    let mut arguments = first.captures.keys().cloned().collect::<Vec<_>>();
                    arguments.push(format!("{tag}::{variant}({runtime})"));
                    // Eligible sibling calls bypass the entry wrapper.
                    definitions.push_str("#[allow(dead_code)]\n");
                    format!("{dispatcher}({})", arguments.join(", "))
                } else {
                    body
                };
                definitions.push_str(&generator.recursive_definition(
                    module,
                    binding.span,
                    &member.name,
                    &parameters,
                    &output,
                    &body,
                ));
            }
            if tail.used {
                definitions.push_str(&format!("enum {tag} {{ {variants} }}\n"));
                let mut parameters = captures;
                parameters.push(format!("mut {state}: {tag}"));
                let body = format!(
                    "#[allow(unreachable_code)] loop {{ break match {state} {{ {arms} }}; }}"
                );
                definitions.push_str(&generator.recursive_definition(
                    module,
                    span,
                    &dispatcher,
                    &parameters,
                    &output,
                    &body,
                ));
            }
            Ok(Some(definitions))
        })
    }
    pub(super) fn recursive_function(
        &mut self,
        definition: &Definition,
        substitutions: &Substitutions,
        ty: &Type,
        mode: SymbolMode<'_>,
    ) -> Result<String, ProjectError> {
        let module = &definition.module;
        let span = definition.binding.span;
        let mut captures = BTreeMap::new();
        collect_captures(
            self,
            &capture_environment(definition),
            &mut captures,
            &mut BTreeSet::new(),
        );
        let key = SpecializationKey {
            module: module.clone(),
            span,
            ty: ty.clone(),
            substitutions: substitutions.clone(),
            captures: captures.clone(),
        };
        if let Some(function) = self.recursive_functions.get(&key).cloned() {
            return function.render(self, module, span, mode);
        }

        let name = format!("__arem_recursive_{}", self.next);
        self.next += 1;
        let once = ty.callable_parts().is_some_and(|(_, _, once)| once);
        let function = Rc::new(RecursiveFunction {
            name: name.clone(),
            ty: ty.clone(),
            captures,
            once,
            arity: declared_stages(&definition.binding).0.len(),
        });
        // Register before emitting so nested specialization can observe the
        // function's captures; the slot is reserved for the definition text.
        self.recursive_functions.insert(key, function.clone());
        let slot = self.recursive_definitions.len();
        self.recursive_definitions.push(String::new());

        // The recursive name resolves to this concrete function, not to another
        // template expansion. Parameters can still shadow that name normally.
        let mut environment = definition.environment.clone();
        environment.insert(
            definition.binding.name.clone(),
            Symbol::Recursive(function.clone()),
        );
        self.recursive_definitions[slot] = self.emit_recursive(
            module,
            &definition.binding,
            substitutions,
            &function,
            &environment,
        )?;
        function.render(self, module, span, mode)
    }
    /// Lower a `let rec a ... and b ...` group to sibling functions.
    ///
    /// Members bypass the specialization path: they are entered as
    /// `Symbol::Recursive` entries with concrete types and a capture set
    /// shared by the whole group, so a sibling call passes exactly the values
    /// the callee expects. Returns one function per member, in group order.
    pub(super) fn mutual_recursion(
        &mut self,
        module: &PathBuf,
        bindings: &[Binding],
        environment: &Environment,
        substitutions: &Substitutions,
    ) -> Result<Vec<Rc<RecursiveFunction>>, ProjectError> {
        let sibling_names: BTreeSet<String> = bindings
            .iter()
            .map(|binding| binding.name.clone())
            .collect();
        // Mutual members bypass the specialization path, so their native types
        // must be fixed now; polymorphic members cannot be lowered.
        let types: Vec<Type> = bindings
            .iter()
            .map(|binding| {
                let ty = crate::infer::normalize_type(
                    &substitute(
                        &self.checked.modules[module].binding_types[&binding.span],
                        substitutions,
                    ),
                    &self.checked.entry().traits,
                    &self.checked.entry().trait_instances,
                )
                .map_err(|message| self.error(module, binding.span, message))?;
                if higher_order::has_type_variables(&ty) {
                    return Err(self.error(
                        module,
                        binding.span,
                        "mutually recursive bindings must have concrete types; annotate the binding",
                    ));
                }
                Ok(ty)
            })
            .collect::<Result<Vec<_>, _>>()?;
        // Shared capture set: each member's free values with sibling names
        // excluded, so mutual references resolve to the group's functions
        // rather than being captured as values. The same source value keeps the
        // same generated name across members, so the union is consistent.
        let mut captures = BTreeMap::new();
        for binding in bindings {
            let mut member_environment = self.binding_environment(module, binding, environment);
            for name in &sibling_names {
                member_environment.remove(name);
            }
            let definition = Definition {
                module: module.clone(),
                binding: binding.clone(),
                environment: member_environment,
                substitutions: substitutions.clone(),
            };
            let mut values = BTreeMap::new();
            collect_captures(
                self,
                &capture_environment(&definition),
                &mut values,
                &mut BTreeSet::new(),
            );
            captures.extend(values);
        }
        // Register every function so bodies can reference one another.
        let functions: Vec<Rc<RecursiveFunction>> = bindings
            .iter()
            .zip(&types)
            .map(|(binding, ty)| {
                let name = format!("__arem_recursive_{}", self.next);
                self.next += 1;
                let once = ty.callable_parts().is_some_and(|(_, _, once)| once);
                Rc::new(RecursiveFunction {
                    name,
                    ty: ty.clone(),
                    captures: captures.clone(),
                    once,
                    arity: declared_stages(binding).0.len(),
                })
            })
            .collect();
        // The whole group is in scope for every member body.
        let mut body_environment = environment.clone();
        for (binding, function) in bindings.iter().zip(&functions) {
            body_environment.insert(binding.name.clone(), Symbol::Recursive(function.clone()));
        }
        if let Some(definitions) = self.emit_mutual_loop(
            module,
            bindings,
            &functions,
            &body_environment,
            substitutions,
        )? {
            self.recursive_definitions.push(definitions);
        } else {
            for (binding, function) in bindings.iter().zip(&functions) {
                let definition = self.emit_recursive(
                    module,
                    binding,
                    substitutions,
                    function,
                    &body_environment,
                )?;
                self.recursive_definitions.push(definition);
            }
        }
        Ok(functions)
    }
}
