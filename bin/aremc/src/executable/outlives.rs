//! Give bounded calls native function signatures so specialization does not
//! identify independent source lifetimes or discard their outlives bounds.

use super::*;
use crate::codegen::lifetime_variables;

impl Generator<'_> {
    pub(super) fn bounded_application_error(&self, module: &PathBuf, span: Span) -> ProjectError {
        self.error(
            module,
            span,
            "executable functions with outlives bounds must be applied by name",
        )
    }

    pub(super) fn bounded_application(
        &mut self,
        module: &PathBuf,
        expression: &Expr,
        environment: &Environment,
        substitutions: &Substitutions,
    ) -> Result<Option<String>, ProjectError> {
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
        let Some(Symbol::Template(definition)) = callee
            .value_path()
            .and_then(|path| environment.get(&path.join(".")))
        else {
            return Ok(None);
        };
        let binding = &definition.binding;
        if binding.outlives.is_empty() {
            return Ok(None);
        }
        let applied = arguments.len().min(binding.parameters.len());
        let actual = self.ty(module, callee.span, substitutions);
        if higher_order::has_type_variables(&actual) {
            return Err(self.error(module, expression.span, "executable application of a function with outlives bounds requires a concrete callable type"));
        }
        let mut captures = BTreeMap::new();
        collect_captures(
            self,
            &capture_environment(definition),
            &mut captures,
            &mut BTreeSet::new(),
        );
        let mut inputs = captures
            .iter()
            .map(|(name, ty)| {
                let place = self.value_place(name);
                if Self::native_copy(ty) {
                    place
                } else {
                    format!("&({place})")
                }
            })
            .collect::<Vec<_>>();
        let name = self.bounded_function(definition, &actual, &captures, applied)?;
        let mut arguments = arguments.into_iter().rev();
        for argument in arguments.by_ref().take(applied) {
            inputs.push(self.expression(module, argument, environment, substitutions)?);
        }
        let mut call = format!("{name}({})", inputs.join(", "));
        for argument in arguments {
            let argument = self.expression(module, argument, environment, substitutions)?;
            call = format!("({call})({argument})");
        }
        Ok(Some(call))
    }

    fn bounded_function(
        &mut self,
        definition: &Rc<Definition>,
        actual: &Type,
        captures: &BTreeMap<String, Type>,
        applied: usize,
    ) -> Result<String, ProjectError> {
        let module = &definition.module;
        let binding = &definition.binding;
        let span = binding.span;
        if self.depth >= 128 {
            return Err(self.error(
                module,
                span,
                "executable specialization nesting limit exceeded for functions with outlives bounds",
            ));
        }
        let partial = applied < binding.parameters.len();
        let checked = &self.checked.modules[module];
        let template = &checked.binding_types[&span];
        let bounds = &checked
            .bindings
            .iter()
            .find(|checked| checked.span == span)
            .expect("checked module-level outlives bounds")
            .outlives;
        let mut lifetimes = BTreeSet::new();
        lifetime_variables(template, &mut lifetimes);
        let mut substitutions = definition.substitutions.clone();
        specialize(template, actual, &mut substitutions);
        // Check the body for every lifetime allowed by the header, even
        // when this call supplies arguments with the same lifetime.
        for lifetime in &lifetimes {
            substitutions.remove(lifetime);
        }
        let signature = crate::infer::normalize_type(
            &substitute(template, &substitutions),
            &self.checked.entry().traits,
            &self.checked.entry().trait_instances,
        )
        .map_err(|message| self.error(module, span, message))?;
        let key = (
            SpecializationKey {
                module: module.clone(),
                span,
                ty: signature.clone(),
                substitutions: substitutions.clone(),
                captures: captures.clone(),
            },
            applied,
        );
        if let Some(name) = self.bounded_functions.get(&key) {
            return Ok(name.clone());
        }
        let name = format!("__arem_bounded_{}", self.next);
        self.next += 1;
        self.bounded_functions.insert(key, name.clone());
        if partial {
            // Check the source body without any extra closure storage bounds.
            self.bounded_function(definition, actual, captures, binding.parameters.len())?;
        }
        lifetime_variables(&signature, &mut lifetimes);
        for ty in captures.values() {
            lifetime_variables(ty, &mut lifetimes);
        }
        let names = lifetimes
            .into_iter()
            .enumerate()
            .map(|(index, id)| (id, format!("'bound{index}")))
            .collect::<BTreeMap<_, _>>();
        let generics = std::iter::once("'env")
            .chain(names.values().map(String::as_str))
            .collect::<Vec<_>>()
            .join(", ");
        // A runtime callable is only valid while every region it may
        // mention remains alive, so the body's environment must be
        // bounded by each named region in the specialized signature.
        let closure_bounds = names
            .values()
            .map(|name| format!("{name}: 'env"))
            .collect::<Vec<_>>();

        let saved_lifetime = std::mem::replace(&mut self.lifetime, "'env".into());
        let saved_names = std::mem::replace(&mut self.named_lifetimes, names);
        let saved_aliases = std::mem::take(&mut self.value_aliases);
        self.depth += 1;
        let lowered = (|| -> Result<(), ProjectError> {
            let mut parameters = Vec::new();
            for (name, ty) in captures {
                let native = self.native(module, span, ty)?;
                if Self::native_copy(ty) {
                    parameters.push(format!("{name}: {native}"));
                } else {
                    parameters.push(format!("{name}: &'env {native}"));
                    self.value_aliases
                        .insert(name.clone(), format!("(*{name})"));
                }
            }
            let mut environment = definition.environment.clone();
            if binding.recursive {
                environment.insert(binding.name.clone(), Symbol::Template(definition.clone()));
            }
            let mut result = &signature;
            // Applied parameters that are not bare bindings are decomposed by
            // re-matching the fresh runtime variable the body is rendered
            // against.
            let mut decompositions: Vec<(String, crate::infer::CheckedPattern)> = Vec::new();
            for parameter in &binding.parameters[..applied] {
                let (argument, following, _) = result.callable_parts().expect("checked function");
                let native = self.native(module, parameter.span, argument)?;
                let name = self.fresh();
                parameters.push(format!("{name}: {native}"));
                match checked.checked_patterns.get(&parameter.span) {
                    Some(crate::infer::CheckedPattern::Binding { name: bound, .. }) => {
                        if bound != "_" {
                            environment.insert(
                                bound.clone(),
                                Symbol::Value {
                                    name: name.clone(),
                                    ty: argument.clone(),
                                },
                            );
                        }
                    }
                    other => {
                        decompositions
                            .push((name, other.expect("checked parameter pattern").clone()));
                    }
                }
                result = following;
            }
            let output = self.native(module, span, result)?;
            let mut bounds = bounds
                .iter()
                .map(|(longer, shorter)| {
                    let longer = self.native(module, span, &substitute(longer, &substitutions))?;
                    let shorter = self.native(module, span, shorter)?;
                    Ok(format!("{longer}: {shorter}"))
                })
                .collect::<Result<Vec<_>, ProjectError>>()?;
            // A runtime callable is only valid while every region it may
            // mention remains alive, so the body's environment must be
            // bounded by each named region in the specialized signature.
            bounds.extend(closure_bounds.iter().cloned());
            let body = {
                #[allow(clippy::type_complexity)]
                let mut render: Box<
                    dyn FnMut(&mut Self, &Environment) -> Result<String, ProjectError>,
                > = if partial {
                    // All stages of the runtime callable share its environment
                    // region. Arguments retained for a later stage must live
                    // at least that long.
                    let mut stage = &signature;
                    for _ in 1..binding.parameters.len() {
                        let (argument, following, _) =
                            stage.callable_parts().expect("checked function");
                        let native = self.native(module, span, argument)?;
                        bounds.push(format!("{native}: 'env"));
                        stage = following;
                    }
                    let substitutions = substitutions.clone();
                    Box::new(move |generator, local| {
                        generator.closure(
                            module,
                            &binding.parameters[applied..],
                            &binding.value,
                            local,
                            &substitutions,
                            result,
                        )
                    })
                } else {
                    let substitutions = substitutions.clone();
                    Box::new(move |generator, local| {
                        generator.expression(module, &binding.value, local, &substitutions)
                    })
                };
                for (name, checked) in decompositions.iter().rev() {
                    let substitutions = substitutions.clone();
                    render = Box::new(move |generator, local| {
                        generator.parameter_match(
                            module,
                            checked.clone(),
                            name,
                            local,
                            &binding.value,
                            &substitutions,
                            |generator, local| render(generator, local),
                        )
                    });
                }
                render(self, &environment)?
            };
            let code = format!(
                "#[allow(dead_code, unused_variables, unused_braces, unused_parens)]\nfn {name}<{generics}>({}) -> {output} where {} {{ {body} }}",
                parameters.join(", "),
                bounds.join(", "),
            );
            let code = self.mark(module, binding.span, code);
            self.bounded_definitions.push(code);
            Ok(())
        })();
        self.depth -= 1;
        self.lifetime = saved_lifetime;
        self.named_lifetimes = saved_names;
        self.value_aliases = saved_aliases;
        lowered.map(|()| name)
    }
}
