//! Function template generation: bodies, captures, and call paths.

use super::*;

impl Generator<'_> {
    pub(super) fn function(
        &mut self,
        binding: &Binding,
        ty: &Type,
        function: &Function,
        environment: &Environment,
        predicates: &[crate::infer::Predicate],
        export: Option<&str>,
    ) -> Result<String, Diagnostic> {
        let mut lifetimes = BTreeSet::new();
        lifetime_variables(ty, &mut lifetimes);
        self.variables = function_type_variables(ty, predicates)
            .into_iter()
            .enumerate()
            .map(|(index, id)| {
                (
                    id,
                    if lifetimes.contains(&id) {
                        format!("'l{index}")
                    } else {
                        format!("T{index}")
                    },
                )
            })
            .collect();
        let mut bounds = predicates
            .iter()
            .map(|predicate| {
                let target = self.native_type(&predicate.self_type, binding.span)?;
                let bound = self.trait_bound_path(predicate, binding.span)?;
                Ok(format!("{target}: {bound}"))
            })
            .collect::<Result<Vec<_>, Diagnostic>>()?;
        if !binding.outlives.is_empty() {
            let checked = self
                .module
                .bindings
                .iter()
                .find(|checked| checked.span == binding.span)
                .expect("checked module-level outlives bounds");
            for (longer, shorter) in &checked.outlives {
                let longer = self.native_type(longer, binding.span)?;
                let shorter = self.native_type(shorter, binding.span)?;
                bounds.push(format!("{longer}: {shorter}"));
            }
        }
        let mut result_type = ty;
        let mut parameters = Vec::new();
        let mut arguments = Vec::new();
        let mut local = environment.clone();
        for parameter in &binding.parameters {
            let Type::Function(argument, result) = result_type else {
                return Err(error(
                    binding.span,
                    "expected an inferred function signature",
                ));
            };
            let rust_type = self.parameter_type(argument, parameter.span)?;
            let name = self.local();
            parameters.push(format!("{name}: {rust_type}"));
            arguments.push(name.clone());
            if parameter.name != "_" {
                local.insert(parameter.name.clone(), Symbol::Local(name));
            }
            result_type = result;
        }
        let mut body = binding.value.as_ref();
        let mut stages = Vec::new();
        while let ExprKind::Function {
            parameters: stage_parameters,
            body: following,
            once,
        } = &body.kind
            && parameters.len() < function.arity
        {
            for parameter in stage_parameters {
                let Some((argument, result, _)) = result_type.callable_parts() else {
                    return Err(error(parameter.span, "expected an inferred callable stage"));
                };
                let native = self.parameter_type(argument, parameter.span)?;
                let name = self.local();
                parameters.push(format!("{name}: {native}"));
                arguments.push(name.clone());
                if parameter.name != "_" {
                    local.insert(parameter.name.clone(), Symbol::Local(name.clone()));
                }
                stages.push((name, native, *once));
                result_type = result;
            }
            body = following;
        }
        let result_type = self.function_result_type(result_type, binding.span)?;
        let generics = generic_arguments(
            &self
                .variables
                .values()
                .filter(|name| name.starts_with('\''))
                .chain(
                    self.variables
                        .values()
                        .filter(|name| !name.starts_with('\'')),
                )
                .cloned()
                .chain(self.callables.iter().map(|(name, _)| name.clone()))
                .collect::<Vec<_>>(),
        );
        bounds.extend(self.callables.iter().map(|(_, bound)| bound.clone()));
        let bounds = if bounds.is_empty() {
            String::new()
        } else {
            format!(" where {}", bounds.join(", "))
        };
        let code = self.expression(body, &local)?;
        let mut body = self.closure_stages(code, &stages, false);
        for (name, _, _) in &stages {
            body = format!("({body})({name})");
        }
        let slots: Vec<_> = self
            .captures
            .get(function)
            .into_iter()
            .flatten()
            .copied()
            .collect();
        let needs_instance = self.needs_instance(*function);
        let mut internal = Vec::new();
        let mut slot_locals = String::new();
        if needs_instance {
            internal.push("__arem_instance: &super::__arem_initialization::Instance".into());
        }
        for slot in &slots {
            let source_type = self.definitions[slot].ty;
            let borrow = if owned_initialized_value(source_type) {
                "&"
            } else {
                ""
            };
            let name = initialized_slot(*slot);
            if needs_instance {
                write!(slot_locals, "let {name} = {borrow}__arem_instance.{name}; ").unwrap();
            } else {
                let ty = self.native_type(source_type, binding.span)?;
                internal.push(format!("{name}: {borrow}{ty}"));
            }
        }
        internal.extend(parameters.iter().cloned());
        let mut code = format!(
            "    pub fn __arem_binding_{}{generics}({}) -> {result_type}{bounds} {{\n        {slot_locals}{body}\n    }}\n",
            function.binding,
            internal.join(", ")
        );
        if let Some(name) = export {
            let parameters = std::iter::once("&self")
                .chain(parameters.iter().map(String::as_str))
                .collect::<Vec<_>>();
            let mut forwarded = Vec::new();
            if needs_instance {
                forwarded.push("self".into());
            } else {
                forwarded.extend(slots.into_iter().map(|slot| {
                    let borrow = if owned_initialized_value(self.definitions[&slot].ty) {
                        "&"
                    } else {
                        ""
                    };
                    format!("{borrow}self.{}", initialized_slot(slot))
                }));
            }
            forwarded.extend(arguments);
            let type_arguments = generic_arguments(
                &self
                    .variables
                    .values()
                    .filter(|name| !name.starts_with('\''))
                    .cloned()
                    .chain(self.callables.iter().map(|(name, _)| name.clone()))
                    .collect::<Vec<_>>(),
            );
            let type_arguments = if type_arguments.is_empty() {
                String::new()
            } else {
                format!("::{type_arguments}")
            };
            writeln!(code,
                "    impl super::__arem_initialization::Instance {{\n        pub fn {name}{generics}({}) -> {result_type}{bounds} {{ __arem_binding_{}{type_arguments}({}) }}\n    }}",
                parameters.join(", "), function.binding, forwarded.join(", "),
            ).unwrap();
        }
        Ok(code)
    }
    pub(super) fn captured_arguments(&self, function: Function) -> Vec<String> {
        if self.needs_instance(function) {
            return vec!["__arem_instance".into()];
        }
        self.captures
            .get(&function)
            .into_iter()
            .flatten()
            .copied()
            .map(|slot| {
                let name = initialized_slot(slot);
                if self.initializing && owned_initialized_value(self.definitions[&slot].ty) {
                    format!("&{name}")
                } else {
                    name
                }
            })
            .collect()
    }
    pub(super) fn named_call_path(
        &mut self,
        function: Function,
        span: Span,
    ) -> Result<String, Diagnostic> {
        let path = function.path();
        let Some(witnesses) = self.module.monad_call_arguments.get(&span) else {
            return Ok(path);
        };
        let definition = &self.definitions[&function];
        let mut lifetimes = BTreeSet::new();
        lifetime_variables(definition.ty, &mut lifetimes);
        let mut arguments = function_type_variables(definition.ty, definition.predicates)
            .into_iter()
            .filter(|id| !lifetimes.contains(id))
            .map(|id| match witnesses.get(&id) {
                Some(ty) => self.native_type(ty, span),
                None => Ok("_".into()),
            })
            .collect::<Result<Vec<_>, _>>()?;
        // Leave the generated callback and thunk types to Rust inference.
        let mut signature = definition.ty;
        for _ in 0..function.arity {
            let (parameter, result, _) =
                signature.callable_parts().expect("checked function arity");
            arguments.extend(std::iter::repeat_n(
                "_".into(),
                callables::parameter_callable_count(parameter),
            ));
            signature = result;
        }
        Ok(format!("{path}::{}", generic_arguments(&arguments)))
    }
}
