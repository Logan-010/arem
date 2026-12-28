//! Binding checking: parameters, annotations, and expected types.

use super::*;

impl Inferencer {
    pub(super) fn binding(
        &mut self,
        environment: &Environment,
        binding: &Binding,
    ) -> Result<Type, Diagnostic> {
        self.binding_expected(environment, binding, None)
    }

    pub(super) fn binding_expected(
        &mut self,
        environment: &Environment,
        binding: &Binding,
        expected: Option<&Type>,
    ) -> Result<Type, Diagnostic> {
        if binding.recursive && binding.parameters.is_empty() && !is_function(&binding.value) {
            return Err(self.error(
                binding.span,
                "recursive bindings must define functions; recursive values are not supported",
            ));
        }
        let mut local = environment.clone();
        let recursive_type = if binding.recursive {
            let ty = self.fresh();
            local.insert(
                binding.name.clone(),
                Scheme::monomorphic(ty.clone()).defined_at(self.location(binding.name_span)),
            );
            Some(ty)
        } else {
            None
        };
        let setup = self.begin_generic_binding(binding)?;
        let mut annotations = self.explicit_type_scope.clone();
        let pending_start = self.pending_trait_methods.len();
        let parameters = self.parameter_types(
            environment,
            &mut local,
            &binding.parameters,
            &mut annotations,
        )?;
        // Seed parameter and result types before the body commits an unknown
        // callable to Fn. In particular, trait signatures may require FnOnce.
        let result = self.fresh();
        let mut ty = result.clone();
        for parameter in parameters.into_iter().rev() {
            ty = Type::function(parameter, ty);
        }
        if let Some(expected) = expected {
            self.unify(&ty, expected, binding.span)?;
        }
        if let Some(recursive_type) = recursive_type {
            self.unify(&recursive_type, &ty, binding.span)?;
        }
        if let Some(annotation) = &binding.annotation {
            let expected = self.annotation(annotation, &mut annotations)?;
            self.unify(&result, &expected, annotation.span)?;
        }
        if binding.parameters.is_empty() {
            self.expression_expected(&local, &binding.value, &mut annotations, &result)?;
        } else {
            self.sync_expression(&local, &binding.value, &mut annotations, Some(&result))?;
        }
        self.finish_generic_binding(environment, binding, &ty, &annotations, &setup)?;
        self.finish_trait_methods(pending_start)?;
        let ty = self.resolve(&ty);
        self.end_generic_binding(setup);
        self.binding_types.insert(binding.span, ty.clone());
        Ok(ty)
    }

    /// Check the members of one `let rec` chain against a shared environment
    /// so that members may reference one another. Each member is otherwise
    /// checked exactly like a single recursive binding, and each generalizes
    /// against the outer environment only, so all members stay monomorphic.
    pub(super) fn binding_group(
        &mut self,
        environment: &Environment,
        bindings: &[Binding],
    ) -> Result<(), Diagnostic> {
        if !bindings.iter().any(|binding| binding.recursive) {
            // Non-recursive bindings keep classic semantics: the binding's own
            // name is not in scope in its initializer.
            for binding in bindings {
                self.binding(environment, binding)?;
            }
            return Ok(());
        }
        let mut local = environment.clone();
        let mut recursive_types = Vec::new();
        for binding in bindings {
            if binding.recursive && binding.parameters.is_empty() && !is_function(&binding.value) {
                return Err(self.error(
                    binding.span,
                    "recursive bindings must define functions; recursive values are not supported",
                ));
            }
            let ty = self.fresh();
            local.insert(
                binding.name.clone(),
                Scheme::monomorphic(ty.clone()).defined_at(self.location(binding.name_span)),
            );
            recursive_types.push(ty);
        }
        for (binding, recursive_type) in bindings.iter().zip(recursive_types) {
            let setup = self.begin_generic_binding(binding)?;
            let mut annotations = self.explicit_type_scope.clone();
            let pending_start = self.pending_trait_methods.len();
            // Parameters bind in a per-member copy so that one member's
            // parameter names cannot leak into another member's body.
            let mut member_environment = local.clone();
            let parameters = self.parameter_types(
                environment,
                &mut member_environment,
                &binding.parameters,
                &mut annotations,
            )?;
            let result = self.fresh();
            let mut ty = result.clone();
            for parameter in parameters.into_iter().rev() {
                ty = Type::function(parameter, ty);
            }
            self.unify(&recursive_type, &ty, binding.span)?;
            if let Some(annotation) = &binding.annotation {
                let expected = self.annotation(annotation, &mut annotations)?;
                self.unify(&result, &expected, annotation.span)?;
            }
            self.expression_expected(
                &member_environment,
                &binding.value,
                &mut annotations,
                &result,
            )?;
            self.finish_generic_binding(environment, binding, &ty, &annotations, &setup)?;
            self.finish_trait_methods(pending_start)?;
            let ty = self.resolve(&ty);
            self.end_generic_binding(setup);
            self.binding_types.insert(binding.span, ty);
        }
        Ok(())
    }

    pub(super) fn parameters(
        &mut self,
        environment: &mut Environment,
        parameters: &[syntax::Parameter],
        annotations: &mut AnnotationVariables,
    ) -> Result<Vec<Type>, Diagnostic> {
        let mut names = BTreeSet::new();
        let mut types = Vec::new();
        for parameter in parameters {
            if parameter.name != "_" && !names.insert(parameter.name.clone()) {
                return Err(self.error(
                    parameter.span,
                    format!("duplicate parameter `{}`", parameter.name),
                ));
            }
            let ty = if let Some(annotation) = &parameter.annotation {
                self.annotation(annotation, annotations)?
            } else {
                self.fresh()
            };
            if parameter.name != "_" {
                environment.insert(
                    parameter.name.clone(),
                    Scheme::monomorphic(ty.clone()).defined_at(self.location(parameter.span)),
                );
                self.binding_types.insert(parameter.span, ty.clone());
            }
            types.push(ty);
        }
        Ok(types)
    }

    pub(super) fn annotation(
        &mut self,
        annotation: &syntax::Type,
        variables: &mut AnnotationVariables,
    ) -> Result<Type, Diagnostic> {
        match &annotation.kind {
            TypeKind::Product(elements) => Ok(Type::Named {
                name: "@tuple".into(),
                arguments: elements
                    .iter()
                    .map(|ty| self.annotation(ty, variables))
                    .collect::<Result<Vec<_>, _>>()?,
            }),
            TypeKind::Borrowed { lifetime, inner } => {
                let mut arguments = vec![self.annotation(inner, variables)?];
                if let Some(name) = lifetime {
                    arguments.push(self.annotation_lifetime(name, variables, annotation.span)?);
                }
                Ok(Type::Named {
                    name: "@ref".into(),
                    arguments,
                })
            }
            TypeKind::Variable(name) => {
                if variables.contains_key(&lifetime_key(name)) {
                    return Err(self.error(annotation.span, "a lifetime cannot be used as a type"));
                }
                if let Some(ty) = variables.get(name) {
                    return Ok(ty.clone());
                }
                let ty = self.fresh();
                variables.insert(name.clone(), ty.clone());
                Ok(ty)
            }
            TypeKind::Function { argument, result } => Ok(Type::function(
                self.annotation(argument, variables)?,
                self.annotation(result, variables)?,
            )),
            TypeKind::Named { path, arguments } => {
                if path
                    .last()
                    .is_some_and(|name| self.at_completion(annotation.span, name))
                {
                    return self.complete_type(path, annotation.span);
                }
                if self.is_core_module() && path == &["String"] {
                    return Err(self.error(
                        annotation.span,
                        "owned String is unavailable in Core; put allocation-backed code in Alloc",
                    ));
                }
                if let Some(ty) =
                    self.projection_annotation(path, arguments, annotation.span, variables)?
                {
                    return Ok(ty);
                }
                let spelling = path.join(".");
                let name = self
                    .type_scope
                    .get(&spelling)
                    .cloned()
                    .or_else(|| crate::stdlib::builtin_type(&spelling).map(|_| spelling.clone()))
                    .ok_or_else(|| {
                        self.error(annotation.span, format!("unknown type `{spelling}`"))
                    })?;
                let arity = self
                    .types
                    .get(&name)
                    .map(|definition| definition.parameters.len())
                    .or_else(|| crate::stdlib::builtin_type(&name).map(|ty| ty.arity))
                    .ok_or_else(|| self.error(annotation.span, format!("unknown type `{name}`")))?;
                if arguments.len() != arity {
                    return Err(self.error(
                        annotation.span,
                        format!(
                            "type `{name}` expects {arity} type argument(s), found {}",
                            arguments.len()
                        ),
                    ));
                }
                let lifetime_count = self.types.get(&name).map_or(0, |ty| ty.lifetime_count);
                if let Some(definition) = self.type_definitions.get(&name) {
                    self.references.insert(annotation.span, definition.clone());
                }
                let ty = Type::Named {
                    name,
                    arguments: arguments
                        .iter()
                        .enumerate()
                        .map(|(index, ty)| {
                            if index < lifetime_count {
                                let TypeKind::Variable(lifetime) = &ty.kind else {
                                    return Err(self
                                        .error(ty.span, "expected a declared lifetime argument"));
                                };
                                self.annotation_lifetime(lifetime, variables, ty.span)
                            } else {
                                self.annotation(ty, variables)
                            }
                        })
                        .collect::<Result<_, _>>()?,
                };
                traits::expand_aliases(&ty, &self.associated_aliases)
                    .map_err(|message| self.error(annotation.span, message))
            }
        }
    }

    pub(super) fn annotation_lifetime(
        &self,
        name: &str,
        variables: &AnnotationVariables,
        span: Span,
    ) -> Result<Type, Diagnostic> {
        variables
            .get(&lifetime_key(name))
            .cloned()
            .map(lifetime_type)
            .ok_or_else(|| self.error(span, format!("undeclared lifetime `'{name}`")))
    }
}
