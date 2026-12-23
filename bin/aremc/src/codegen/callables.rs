//! Pure library callback parameters use native Rust generics, not boxed runtime
//! callables. Each parameter has its own concrete Rust callable identity.
use super::*;

impl Generator<'_> {
    pub(super) fn function_result_type(
        &mut self,
        ty: &Type,
        span: Span,
    ) -> Result<String, Diagnostic> {
        if let Some(result) = io::action_result(ty) {
            self.io_support.inline = true;
            return Ok(format!(
                "super::__arem_io::IO<impl {}>",
                self.io_thunk_bound(result, span)?
            ));
        }
        if let Some((argument, result, once)) = exported_single_callable(ty) {
            return Ok(format!(
                "impl {}",
                self.callable_bound(argument, result, once, span)?
            ));
        }
        if let Some((argument, next, once)) = two_stage_callable(ty) {
            let argument = self.native_type(argument, span)?;
            let (input, output, next_once) = single_callable(next).expect("checked final stage");
            let next = self.callable_bound(input, output, next_once, span)?;
            let stage = if once { "Consuming" } else { "Reusable" };
            self.uses_callable_stages = true;
            return Ok(format!(
                "impl super::__arem_callable_stages::{stage}<{argument}, Next: {next}>"
            ));
        }
        self.native_type(ty, span)
    }

    fn callable_bound(
        &mut self,
        argument: &Type,
        result: &Type,
        once: bool,
        span: Span,
    ) -> Result<String, Diagnostic> {
        let argument = self.native_type(argument, span)?;
        let result = self.native_type(result, span)?;
        let trait_name = if once { "FnOnce" } else { "Fn" };
        Ok(format!("::core::ops::{trait_name}({argument}) -> {result}"))
    }

    pub(super) fn partial_application(
        &mut self,
        function: Function,
        callee: &Expr,
        span: Span,
        arguments: &[&Expr],
        environment: &Environment,
    ) -> Result<String, Diagnostic> {
        if self.expanding_partials.contains(&function) {
            return Err(error(
                span,
                "recursive partial application cannot be expanded in a Rust library",
            ));
        }
        if self.expanding_partials.len() >= 64 {
            return Err(error(
                span,
                "Rust library partial application expansion limit exceeded",
            ));
        }
        let definition = &self.definitions[&function];
        let actual = &self.expression_types[&callee.span];
        self.check_local_callable(actual, span)?;
        let first =
            self.expression(arguments.last().expect("application argument"), environment)?;
        let captured = self.local();

        // Specialize a lexical copy of the checked body. Calling the uncurried
        // Rust function here would move each capture on every invocation, even
        // when the source body only borrows it.
        let mut replacements = BTreeMap::new();
        match_types(definition.ty, actual, &mut replacements);
        if let Some(arguments) = self.module.monad_call_arguments.get(&callee.span) {
            replacements.extend(arguments.clone());
        }
        let (checks, capture_type) = if definition.binding.outlives.is_empty() {
            (String::new(), String::new())
        } else {
            let checks = self.partial_outlives_checks(function, &replacements, span)?;
            let (input, _, _) = actual.callable_parts().expect("named function type");
            let capture_type =
                if input.callable_parts().is_some() || io::action_result(input).is_some() {
                    String::new()
                } else {
                    format!(": {}", self.native_type(input, span)?)
                };
            (checks, capture_type)
        };
        let mut module = self.checked.modules[&definition.source.path].clone();
        for ty in module
            .expression_types
            .values_mut()
            .chain(module.binding_types.values_mut())
        {
            *ty = ty.replace(&replacements);
        }
        for method in module.generic_trait_methods.values_mut() {
            method.self_type = method.self_type.replace(&replacements);
            for argument in &mut method.arguments {
                *argument = argument.replace(&replacements);
            }
        }
        for arguments in module.monad_call_arguments.values_mut() {
            for argument in arguments.values_mut() {
                *argument = argument.replace(&replacements);
            }
        }
        for pattern in module.checked_patterns.values_mut() {
            *pattern = pattern.clone().map_types(&|ty| ty.replace(&replacements));
        }
        let mut expanding_partials = self.expanding_partials.clone();
        expanding_partials.push(function);
        let mut body = Generator {
            checked: self.checked,
            definitions: self.definitions,
            expanding_partials,
            partial_error: None,
            module: &module,
            method_functions: self.method_functions,
            used_traits: BTreeSet::new(),
            next_local: self.next_local,
            calls: BTreeSet::new(),
            trait_calls: BTreeSet::new(),
            initialized: BTreeSet::new(),
            initializing: self.initializing,
            captures: self.captures,
            instance_dispatch: self.instance_dispatch,
            expression_types: &module.expression_types,
            unsupported: None,
            no_std: self.no_std,
            uses_alloc: false,
            uses_callable_contracts: false,
            uses_callable_stages: false,
            uses_callable_selection: false,
            io_support: io::Support::default(),
            uses_hosted_io: false,
            records: self.records,
            used_records: BTreeSet::new(),
            checked_patterns: &module.checked_patterns,
            variables: self.variables.clone(),
            callables: Vec::new(),
        };
        // The first named stage has no local captures of its own. Bind its
        // input directly, retaining the concrete type of a supplied callback.
        let mut local = definition.environment.clone();
        let parameters = &definition.binding.parameters;
        if parameters[0].name != "_" {
            local.insert(parameters[0].name.clone(), Symbol::Local(captured.clone()));
        }
        let (_, remaining, _) = actual.callable_parts().expect("named function type");
        let code = body.closure(
            &parameters[1..],
            &definition.binding.value,
            remaining,
            &local,
        );
        self.unsupported = body.unsupported;
        let code = code.map_err(|diagnostic| {
            self.partial_error = Some(
                body.partial_error
                    .unwrap_or_else(|| definition.source.error(diagnostic)),
            );
            error(span, "could not lower the partially applied function")
        })?;
        self.next_local = body.next_local;
        self.calls.extend(body.calls);
        self.trait_calls.extend(body.trait_calls);
        self.initialized.extend(body.initialized);
        self.used_records.extend(body.used_records);
        self.used_traits.extend(body.used_traits);
        self.uses_alloc |= body.uses_alloc;
        self.uses_callable_contracts |= body.uses_callable_contracts;
        self.uses_callable_stages |= body.uses_callable_stages;
        self.uses_callable_selection |= body.uses_callable_selection;
        self.io_support.merge(body.io_support);
        self.uses_hosted_io |= body.uses_hosted_io;
        let code = format!("{{ let {captured}{capture_type} = {first}; {checks}{code} }}");
        self.callback_application(
            &code,
            &arguments[..arguments.len() - 1],
            environment,
            Some(remaining),
        )
    }

    fn partial_outlives_checks(
        &mut self,
        function: Function,
        replacements: &BTreeMap<u32, Type>,
        span: Span,
    ) -> Result<String, Diagnostic> {
        let definition = &self.definitions[&function];
        let checked = self.checked.modules[&definition.source.path]
            .bindings
            .iter()
            .find(|checked| checked.span == definition.binding.span)
            .expect("checked module-level outlives bounds");
        let mut checks = String::new();
        for (longer, shorter) in &checked.outlives {
            let longer = longer.replace(replacements);
            let shorter = shorter.replace(replacements);
            let mut variables = BTreeSet::new();
            type_variables(&longer, &mut variables);
            type_variables(&shorter, &mut variables);
            if variables.iter().any(|id| !self.variables.contains_key(id))
                || records::elided_borrow(&longer)
            {
                return Err(error(
                    span,
                    "partial application requires named lifetimes for its specialized outlives bounds",
                ));
            }
            let shorter = self.native_type(&shorter, span)?;
            let longer = match &longer {
                Type::Named { name, .. } if name == "@lifetime" => {
                    format!("&{} ()", self.native_type(&longer, span)?)
                }
                _ => self.native_type(&longer, span)?,
            };
            // A reference outlives another lifetime exactly when its own
            // lifetime does. A type-only witness checks that without a call.
            write!(
                checks,
                "let _: super::__arem_callable_contracts::Outlives<{shorter}, {longer}>; "
            )
            .unwrap();
        }
        self.uses_callable_contracts = true;
        // Check the source body with its universal bounds too. An inline
        // specialization may make two distinct source lifetimes coincide.
        self.calls.insert(function);
        Ok(checks)
    }

    pub(super) fn check_local_callable(&self, ty: &Type, span: Span) -> Result<(), Diagnostic> {
        let mut variables = BTreeSet::new();
        type_variables(ty, &mut variables);
        if variables.iter().any(|id| !self.variables.contains_key(id)) {
            return Err(error(
                span,
                "polymorphic local callable values need concrete annotations in Rust libraries",
            ));
        }
        Ok(())
    }

    pub(super) fn closure(
        &mut self,
        parameters: &[crate::syntax::Parameter],
        body: &Expr,
        ty: &Type,
        environment: &Environment,
    ) -> Result<String, Diagnostic> {
        self.check_local_callable(ty, body.span)?;
        let fresh_borrow = parameters.len() == 1
            && exported_single_callable(ty).is_some_and(
                |(argument, _, _)| matches!(argument, Type::Named { name, arguments } if name == "@ref" && arguments.len() == 1),
            );
        let mut local = environment.clone();
        let mut stages = Vec::new();
        let mut ty = ty;
        for parameter in parameters {
            let (argument, result, once) = ty.callable_parts().expect("checked closure parameter");
            let native = if io::action_result(argument).is_some() {
                "_".into()
            } else {
                self.native_type(argument, parameter.span)?
            };
            let name = self.local();
            if parameter.name != "_" {
                local.insert(parameter.name.clone(), Symbol::Local(name.clone()));
            }
            stages.push((name, native, once));
            ty = result;
        }
        let body = self.expression(body, &local)?;
        Ok(self.closure_stages(body, &stages, fresh_borrow))
    }

    pub(super) fn closure_stages(
        &mut self,
        mut body: String,
        stages: &[(String, String, bool)],
        fresh_borrow: bool,
    ) -> String {
        self.uses_callable_contracts |= !stages.is_empty();
        // A generic argument type would fix a reference to one lifetime.
        // An independent result lets a unary closure accept a fresh borrow.
        let borrowed = if fresh_borrow { "_ref" } else { "" };
        for (name, native, once) in stages.iter().rev() {
            if *once {
                // Even a capture-free source FnOnce must lower to a consuming
                // closure. Each stage owns a fresh non-Copy, zero-sized token.
                let token = self.local();
                body = format!(
                    "{{ let {token} = super::__arem_callable_contracts::Once; \
                     super::__arem_callable_contracts::consuming{borrowed}(move |{name}: {native}| \
                     {{ let _consumed = {token}; {body} }}) }}"
                );
            } else {
                body = format!(
                    "super::__arem_callable_contracts::reusable{borrowed}(move |{name}: {native}| {{ {body} }})"
                );
            }
        }
        body
    }

    pub(super) fn parameter_type(&mut self, ty: &Type, span: Span) -> Result<String, Diagnostic> {
        if io::action_result(ty).is_some() {
            return self.io_parameter_type(ty, span);
        }
        if ty.callable_parts().is_none() {
            return self.native_type(ty, span);
        }
        self.callback_type(ty, span)
    }

    fn callback_type(&mut self, ty: &Type, span: Span) -> Result<String, Diagnostic> {
        let (argument, result, once) = ty.callable_parts().expect("callable parameter");
        if contains_callable(argument) {
            return Err(error(
                span,
                "callbacks taking callable arguments need a first-class library callable representation, which is not implemented yet",
            ));
        }
        if result.callable_parts().is_none()
            && explicit_borrows(result) > 0
            && explicit_borrows(argument) != 1
        {
            return Err(error(
                span,
                "borrowed callback results without a single elided reference input require explicit library lifetime relationships, which are not implemented yet",
            ));
        }
        let index = self.callables.len();
        let name = format!("F{index}");
        self.callables.push((name.clone(), String::new()));
        let (argument, binder) = if io::action_result(argument).is_some() {
            (
                self.callback_action_type(argument, "'io", span)?,
                "for<'io> ",
            )
        } else {
            (self.native_type(argument, span)?, "")
        };
        let result = self.parameter_type(result, span)?;
        self.callables[index].1 = format!(
            "{name}: {binder}::core::ops::{}({argument}) -> {result}",
            if once { "FnOnce" } else { "Fn" }
        );
        Ok(name)
    }

    pub(super) fn callback_application(
        &mut self,
        name: &str,
        arguments: &[&Expr],
        environment: &Environment,
        mut signature: Option<&Type>,
    ) -> Result<String, Diagnostic> {
        let mut code = name.to_owned();
        // Curried calls evaluate each returned stage before the next argument,
        // rather than evaluating every argument before the first callback call.
        for argument in arguments.iter().rev() {
            let mut value = self.expression(argument, environment)?;
            if let Some((input, output, _)) = signature.and_then(Type::callable_parts) {
                if io::action_result(input).is_some() {
                    value = self.box_callback_action(&value, input);
                }
                signature = Some(output);
            }
            code = format!("({code})({value})");
        }
        Ok(code)
    }
}

// Matches the generic parameters introduced by parameter_type, including
// thunks returned by callbacks.
pub(super) fn parameter_callable_count(ty: &Type) -> usize {
    if let Some(result) = io::action_result(ty) {
        1 + parameter_callable_count(result)
    } else if let Some((_, result, _)) = ty.callable_parts() {
        1 + parameter_callable_count(result)
    } else {
        0
    }
}

pub(super) fn after_arguments(mut ty: &Type, arity: usize) -> &Type {
    for _ in 0..arity {
        ty = ty.callable_parts().expect("checked named function arity").1;
    }
    ty
}

pub(super) fn single_callable(ty: &Type) -> Option<(&Type, &Type, bool)> {
    let (argument, result, once) = ty.callable_parts()?;
    (!contains_callable(argument) && !contains_callable(result) && explicit_borrows(result) == 0)
        .then_some((argument, result, once))
}

fn two_stage_callable(ty: &Type) -> Option<(&Type, &Type, bool)> {
    let (argument, next, once) = ty.callable_parts()?;
    (!contains_callable(argument)
        && explicit_borrows(argument) == 0
        && single_callable(next).is_some())
    .then_some((argument, next, once))
}

pub(super) fn supports_callable_result(ty: &Type) -> bool {
    single_callable(ty).is_some() || two_stage_callable(ty).is_some()
}

fn exported_single_callable(ty: &Type) -> Option<(&Type, &Type, bool)> {
    let (argument, result, once) = ty.callable_parts()?;
    (!contains_callable(argument) && !contains_callable(result) && !records::elided_borrow(result))
        .then_some((argument, result, once))
}

pub(super) fn supports_function_result(ty: &Type) -> bool {
    exported_single_callable(ty).is_some() || two_stage_callable(ty).is_some()
}

fn match_types(template: &Type, actual: &Type, replacements: &mut BTreeMap<u32, Type>) {
    match (template, actual) {
        (Type::Variable(id), actual) => {
            replacements.insert(*id, actual.clone());
        }
        (Type::Function(a, b), Type::Function(x, y)) => {
            match_types(a, x, replacements);
            match_types(b, y, replacements);
        }
        (
            Type::Named { name: a, arguments },
            Type::Named {
                name: b,
                arguments: actual,
            },
        ) if a == b => {
            for (argument, actual) in arguments.iter().zip(actual) {
                match_types(argument, actual, replacements);
            }
        }
        _ => {}
    }
}

pub(super) fn contains_callable(ty: &Type) -> bool {
    ty.callable_parts().is_some()
        || match ty {
            Type::Named { arguments, .. } => arguments.iter().any(contains_callable),
            _ => false,
        }
}

fn explicit_borrows(ty: &Type) -> usize {
    match ty {
        Type::Named { name, arguments } => {
            usize::from(name == "@ref") + arguments.iter().map(explicit_borrows).sum::<usize>()
        }
        _ => 0,
    }
}
