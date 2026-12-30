//! Let-polymorphic ordinary trait predicates and qualified associated projections.
//! Projection equalities are not assumed injective and are never silently turned
//! into extra constraints on an explicitly bounded signature.

use super::traits::{Obligation, is_projection, projection_name, projection_parts};
use super::*;

pub(super) struct BindingSetup {
    scope: AnnotationVariables,
    given_start: usize,
    monad_start: usize,
    declared: Vec<(String, Type, Span)>,
    predicates: Vec<Predicate>,
    obligation_start: usize,
    equality_start: usize,
}

impl Inferencer {
    pub(super) fn resolve_predicate(&self, predicate: &Predicate) -> Predicate {
        Predicate {
            trait_name: predicate.trait_name.clone(),
            arguments: predicate
                .arguments
                .iter()
                .map(|ty| self.resolve(ty))
                .collect(),
            self_type: self.resolve(&predicate.self_type),
            associated: predicate
                .associated
                .iter()
                .map(|(name, ty)| (name.clone(), self.resolve(ty)))
                .collect(),
        }
    }

    pub(super) fn given_projection(&self, name: &str, arguments: &[Type]) -> Option<&Type> {
        let (trait_name, associated) = projection_parts(name)?;
        let (target, arguments) = arguments.split_first()?;
        self.given_predicates.iter().rev().find_map(|given| {
            let value = given.associated.get(associated)?;
            (given.trait_name == trait_name
                && given.arguments.len() == arguments.len()
                && self.resolve_with_bounds(&given.self_type, false, false) == *target
                && given
                    .arguments
                    .iter()
                    .zip(arguments)
                    .all(|(given, actual)| {
                        self.resolve_with_bounds(given, false, false) == *actual
                    }))
            .then_some(value)
        })
    }

    pub(super) fn expand_projection(&self, name: &str, arguments: &[Type]) -> Option<Type> {
        let (trait_name, associated) = projection_parts(name)?;
        let Type::Named {
            name: target,
            arguments: target_args,
        } = arguments.first()?
        else {
            return None;
        };
        if !supported_trait_target(trait_name, target_args) {
            return None;
        }
        let instance = self.trait_instances.get(&(
            trait_name.into(),
            target.clone(),
            arguments[1..1 + self.traits[trait_name].parameters.len()].to_vec(),
        ))?;
        let canonical = self.traits.get(trait_name)?.associated.get(associated)?;
        instance
            .expand_for_target(
                &Type::Named {
                    name: canonical.clone(),
                    arguments: arguments[1 + self.traits[trait_name].parameters.len()..].to_vec(),
                },
                &self.traits[trait_name],
                target_args,
            )
            .ok()
    }

    pub(super) fn projection_annotation(
        &mut self,
        path: &[String],
        arguments: &[syntax::Type],
        span: Span,
        variables: &mut AnnotationVariables,
    ) -> Result<Option<Type>, Diagnostic> {
        let Some((associated, prefix)) = path.split_last() else {
            return Ok(None);
        };
        let Some(trait_name) = self.trait_scope.get(&prefix.join(".")).cloned() else {
            return Ok(None);
        };
        let canonical = self.traits[&trait_name]
            .associated
            .get(associated)
            .cloned()
            .ok_or_else(|| {
                self.error(
                    span,
                    format!(
                        "trait `{}` has no associated type `{associated}`",
                        prefix.join(".")
                    ),
                )
            })?;
        if self.binding_depth == 0 {
            return Err(self.error(
                span,
                "qualified associated projections currently require a value binding signature",
            ));
        }
        let trait_arity = self.traits[&trait_name].parameters.len();
        let arity = self.types[&canonical].parameters.len() + 1 + trait_arity;
        if arguments.len() != arity {
            return Err(self.error(span, format!("associated projection expects {arity} type argument(s), including Self, found {}", arguments.len())));
        }
        let arguments = arguments
            .iter()
            .map(|ty| self.annotation(ty, variables))
            .collect::<Result<Vec<_>, _>>()?;
        self.obligations.push(Obligation {
            predicate: Predicate {
                trait_name: trait_name.clone(),
                arguments: arguments[1..1 + trait_arity].to_vec(),
                self_type: arguments[0].clone(),
                associated: BTreeMap::new(),
            },
            span,
        });
        Ok(Some(Type::Named {
            name: projection_name(&trait_name, associated),
            arguments,
        }))
    }

    pub(super) fn begin_generic_binding(
        &mut self,
        binding: &Binding,
    ) -> Result<BindingSetup, Diagnostic> {
        if self.binding_depth != 0 && !binding.outlives.is_empty() {
            return Err(self.error(
                binding.span,
                "outlives bounds require a module-level function binding",
            ));
        }
        let scope = self.explicit_type_scope.clone();
        let given_start = self.given_predicates.len();
        let mut declared = Vec::new();
        for parameter in &binding.type_parameters {
            let ty = self.fresh();
            let name = if parameter.lifetime {
                lifetime_key(&parameter.name)
            } else {
                parameter.name.clone()
            };
            self.explicit_type_scope.insert(name.clone(), ty.clone());
            declared.push((name, ty, parameter.span));
        }
        if !binding.outlives.is_empty() {
            let parameter_type = |index: usize| {
                let variable = declared[index].1.clone();
                if binding.type_parameters[index].lifetime {
                    lifetime_type(variable)
                } else {
                    variable
                }
            };
            let bounds = binding
                .outlives
                .iter()
                .map(|&(longer, shorter)| (parameter_type(longer), parameter_type(shorter)))
                .collect();
            self.binding_outlives.insert(binding.span, bounds);
        }
        let mut predicates = Vec::new();
        for parameter in &binding.type_parameters {
            for bound in &parameter.bounds {
                if let Some(name) = bound.path.last()
                    && self.at_completion(bound.span, name)
                {
                    return self.complete_trait(&bound.path, bound.span);
                }
                let spelling = bound.path.join(".");
                let trait_name = self.trait_scope.get(&spelling).cloned().ok_or_else(|| {
                    self.error(bound.span, format!("unknown trait bound `{spelling}`"))
                })?;
                if let Some(definition) = self.trait_definitions.get(&trait_name) {
                    self.references.insert(bound.span, definition.clone());
                }
                let arity = self.traits[&trait_name].parameters.len();
                if bound.arguments.len() != arity {
                    return Err(self.error(
                        bound.span,
                        format!("trait bound expects {arity} type argument(s)"),
                    ));
                }
                let mut variables = self.explicit_type_scope.clone();
                let arguments = bound
                    .arguments
                    .iter()
                    .map(|ty| self.annotation(ty, &mut variables))
                    .collect::<Result<Vec<_>, _>>()?;
                let mut associated = BTreeMap::new();
                for (name, value) in &bound.associated {
                    let canonical =
                        self.traits[&trait_name]
                            .associated
                            .get(name)
                            .ok_or_else(|| {
                                self.error(
                                    value.span,
                                    format!("trait `{spelling}` has no associated type `{name}`"),
                                )
                            })?;
                    if !self.types[canonical].parameters.is_empty() {
                        return Err(self.error(
                            value.span,
                            "associated equality bounds require a non-generic associated type",
                        ));
                    }
                    let ty = self.annotation(value, &mut variables)?;
                    if associated.insert(name.clone(), ty).is_some() {
                        return Err(self.error(
                            value.span,
                            format!("duplicate associated type equality `{name}`"),
                        ));
                    }
                }
                if variables
                    .keys()
                    .any(|name| !self.explicit_type_scope.contains_key(name))
                {
                    return Err(self.error(bound.span, "undeclared type parameter in trait bound"));
                }
                let predicate = Predicate {
                    trait_name,
                    arguments,
                    self_type: self.explicit_type_scope[&parameter.name].clone(),
                    associated,
                };
                if predicates
                    .iter()
                    .any(|given| same_trait_application(given, &predicate))
                {
                    return Err(self.error(bound.span, "duplicate resolved trait bound"));
                }
                predicates.push(predicate);
            }
        }
        self.given_predicates.extend(predicates.clone());
        self.binding_depth += 1;
        Ok(BindingSetup {
            scope,
            given_start,
            monad_start: self.inferred_monad_targets.len(),
            declared,
            predicates,
            obligation_start: self.obligations.len(),
            equality_start: self.projection_equalities.len(),
        })
    }

    pub(super) fn end_generic_binding(&mut self, setup: BindingSetup) {
        self.explicit_type_scope = setup.scope;
        self.given_predicates.truncate(setup.given_start);
        self.inferred_monad_targets.truncate(setup.monad_start);
        self.binding_depth -= 1;
    }

    pub(super) fn predicate_is_satisfied(
        &self,
        predicate: &Predicate,
        span: Span,
    ) -> Result<bool, Diagnostic> {
        let ty = self.resolve(&predicate.self_type);
        let rust_checked = self.traits[&predicate.trait_name].rust_checked_bound();
        if matches!(ty, Type::Function(..)) && !rust_checked {
            return Err(self.error(span, "trait method dispatch requires a named Self type; function targets are not supported"));
        }
        let mut variables = BTreeSet::new();
        ty.free_variables(&mut variables);
        for argument in &predicate.arguments {
            self.resolve(argument).free_variables(&mut variables);
        }
        // A named Monad family forwards every target parameter and has no
        // implementation bounds, so its evidence does not depend on them.
        let named_monad =
            predicate.trait_name == "Core.Monad.Monad" && matches!(ty, Type::Named { .. });
        if !variables.is_empty() && !named_monad {
            return Ok(false);
        }
        if rust_checked {
            return Ok(true);
        }
        if let Type::Named { name, arguments } = &ty {
            if !supported_trait_target(&predicate.trait_name, arguments) {
                return Err(self.error(span, "generic ordinary trait targets or unresolved projections are not supported here"));
            }
            if self.trait_instances.contains_key(&(
                predicate.trait_name.clone(),
                name.clone(),
                predicate
                    .arguments
                    .iter()
                    .map(|ty| self.resolve(ty))
                    .collect(),
            )) {
                return Ok(true);
            }
        }
        Err(self.error(
            span,
            format!(
                "type mismatch: no implementation of `{}` for `{ty}`",
                predicate.trait_name
            ),
        ))
    }

    fn check_associated_equalities(
        &mut self,
        predicate: &Predicate,
        span: Span,
    ) -> Result<bool, Diagnostic> {
        let mut proven = true;
        for (name, expected) in &predicate.associated {
            let projection = self.associated_projection(predicate, name);
            let actual = self.resolve(&projection);
            if actual == projection {
                proven &= actual == self.resolve(expected);
            } else {
                self.unify(&actual, expected, span)?;
            }
        }
        Ok(proven)
    }

    fn associated_projection(&self, predicate: &Predicate, name: &str) -> Type {
        Type::Named {
            name: projection_name(&predicate.trait_name, name),
            arguments: std::iter::once(&predicate.self_type)
                .chain(&predicate.arguments)
                .map(|ty| self.resolve(ty))
                .collect(),
        }
    }

    fn validate_explicit_parameters(
        &self,
        environment: &Environment,
        binding: &Binding,
        ty: &Type,
        annotations: &AnnotationVariables,
        setup: &BindingSetup,
    ) -> Result<(), Diagnostic> {
        if setup.declared.is_empty() {
            return Ok(());
        }
        let generalized = self.generalize(environment, ty).variables;
        let mut distinct = BTreeSet::new();
        for (name, variable, span) in &setup.declared {
            let name = name.strip_prefix("@lifetime:").unwrap_or(name);
            let resolved = self.resolve(variable);
            let Type::Variable(id) = resolved else {
                return Err(self.error(
                    *span,
                    format!("explicit type parameter `'{name}` cannot specialize to {resolved}"),
                ));
            };
            if !distinct.insert(id) {
                return Err(self.error(
                    *span,
                    "explicit type parameters must remain universally distinct",
                ));
            }
            if self.numeric_constraints.contains_key(&id) {
                return Err(self.error(*span, "numeric operators on explicit type parameters require numeric trait bridges, which are not implemented yet"));
            }
            if !generalized.contains(&id) {
                return Err(self.error(*span, "explicit type parameter is unused or constrained by a captured monomorphic value"));
            }
        }
        for name in annotations.keys() {
            if !setup.scope.contains_key(name)
                && !setup
                    .declared
                    .iter()
                    .any(|(declared, _, _)| declared == name)
            {
                return Err(self.error(
                    binding.span,
                    format!("undeclared explicit type parameter `'{name}`"),
                ));
            }
        }
        Ok(())
    }

    pub(super) fn finish_generic_binding(
        &mut self,
        environment: &Environment,
        binding: &Binding,
        ty: &Type,
        annotations: &AnnotationVariables,
        setup: &BindingSetup,
    ) -> Result<(), Diagnostic> {
        self.validate_explicit_parameters(environment, binding, ty, annotations, setup)?;
        let mut obligations: Vec<_> = self.obligations.drain(setup.obligation_start..).collect();
        obligations.extend(
            setup
                .predicates
                .iter()
                .cloned()
                .map(|predicate| Obligation {
                    predicate,
                    span: binding.span,
                }),
        );
        for obligation in &obligations {
            let required = self.resolve_predicate(&obligation.predicate);
            let candidates = self
                .given_predicates
                .iter()
                .map(|predicate| self.resolve_predicate(predicate))
                .filter(|given| {
                    given.trait_name == required.trait_name && given.self_type == required.self_type
                })
                .collect::<Vec<_>>();
            if candidates.len() == 1 {
                for (actual, expected) in required.arguments.iter().zip(&candidates[0].arguments) {
                    self.unify(actual, expected, obligation.span)?;
                }
            }
        }
        let mut numeric = BTreeSet::new();
        for obligation in &obligations {
            if crate::operators::is_operator_trait(&obligation.predicate.trait_name) {
                continue;
            }
            self.resolve(&obligation.predicate.self_type)
                .free_variables(&mut numeric);
            for argument in &obligation.predicate.arguments {
                self.resolve(argument).free_variables(&mut numeric);
            }
        }
        self.default_numeric_variables(&numeric);
        let mut associated_outputs = BTreeMap::new();
        for obligation in &obligations {
            let predicate = &obligation.predicate;
            for (name, ty) in &predicate.associated {
                let projection = self.associated_projection(predicate, name);
                if let Some(previous) = associated_outputs.insert(projection, ty.clone()) {
                    self.unify(&previous, ty, obligation.span)?;
                }
            }
            self.check_associated_equalities(predicate, obligation.span)?;
            self.predicate_is_satisfied(predicate, obligation.span)?;
        }
        self.finish_projection_equalities(setup.equality_start)?;

        let mut determined = BTreeSet::new();
        fn bare_variables(ty: &Type, result: &mut BTreeSet<u32>) {
            match ty {
                Type::Variable(id) => {
                    result.insert(*id);
                }
                Type::Named { arguments, .. } if !is_projection(ty) => {
                    for argument in arguments {
                        bare_variables(argument, result);
                    }
                }
                Type::Function(a, b) => {
                    bare_variables(a, result);
                    bare_variables(b, result);
                }
                _ => {}
            }
        }
        let resolved = self.resolve(ty);
        let strict_value = resolved.callable_parts().is_none();
        if strict_value && !setup.declared.is_empty() {
            return Err(self.error(
                binding.span,
                "strict values cannot declare generic parameters; use a function to construct the value",
            ));
        }
        bare_variables(&resolved, &mut determined);
        let mut input_monads = BTreeSet::new();
        let mut signature = &resolved;
        while let Some((argument, result, _)) = signature.callable_parts() {
            if let Some((target, _)) = monad_action_parts(argument) {
                input_monads.insert(target.clone());
            }
            signature = result;
        }
        let weak_numbers: BTreeSet<_> = self
            .numeric_constraints
            .keys()
            .filter_map(|id| {
                if let Type::Variable(id) = self.resolve(&Type::Variable(*id)) {
                    Some(id)
                } else {
                    None
                }
            })
            .collect();
        determined.extend(&weak_numbers);
        let mut captured = BTreeSet::new();
        for scheme in environment.values() {
            let mut variables = BTreeSet::new();
            self.resolve(&scheme.ty).free_variables(&mut variables);
            for predicate in &scheme.predicates {
                for ty in predicate.types() {
                    self.resolve(ty).free_variables(&mut variables);
                }
            }
            captured.extend(variables.difference(&scheme.variables).copied());
        }
        determined.extend(&captured);
        let given: Vec<_> = self
            .given_predicates
            .iter()
            .map(|predicate| self.resolve_predicate(predicate))
            .collect();
        let mut predicates = BTreeMap::new();
        let generalized = self.generalize(environment, ty).variables;
        for obligation in obligations {
            let equalities_proven =
                self.check_associated_equalities(&obligation.predicate, obligation.span)?;
            let mut predicate = self.resolve_predicate(&obligation.predicate);
            if self.predicate_is_satisfied(&predicate, obligation.span)? {
                continue;
            }
            let supplied = given
                .iter()
                .find(|given| same_trait_application(given, &predicate));
            if !setup.declared.is_empty() && supplied.is_none() {
                return Err(self.error(
                    obligation.span,
                    format!(
                        "undeclared trait bound: {} requires {}",
                        predicate.self_type, predicate.trait_name
                    ),
                ));
            }
            if let Some(supplied) = supplied {
                if !equalities_proven {
                    return Err(self.error(
                        obligation.span,
                        "cannot prove associated type equality from the declared trait bounds",
                    ));
                }
                predicate = supplied.clone();
            }
            if strict_value {
                // Check a strict initializer's obligations once in the
                // surrounding scope, where its uses can fix its storage type.
                self.obligations.push(Obligation {
                    predicate,
                    span: obligation.span,
                });
                continue;
            }
            let mut variables = BTreeSet::new();
            for ty in predicate.types() {
                ty.free_variables(&mut variables);
            }
            let known_monad = predicate.trait_name == "Core.Monad.Monad"
                && (supplied.is_some() || input_monads.contains(&predicate.self_type));
            if !known_monad && !variables.is_subset(&determined) {
                return Err(self.error(obligation.span, "ambiguous trait constraint: Self is not determined by the function type; associated projections are not injective"));
            }
            if variables.is_disjoint(&generalized)
                && (!variables.is_disjoint(&captured) || variables.is_subset(&weak_numbers))
            {
                self.obligations.push(Obligation {
                    predicate: predicate.clone(),
                    span: obligation.span,
                });
            }
            let key = (
                predicate.trait_name.clone(),
                predicate.arguments.clone(),
                predicate.self_type.clone(),
            );
            match predicates.entry(key) {
                std::collections::btree_map::Entry::Vacant(entry) => {
                    entry.insert(predicate);
                }
                std::collections::btree_map::Entry::Occupied(mut entry) => {
                    entry.get_mut().associated.extend(predicate.associated);
                }
            }
        }
        self.binding_predicates
            .insert(binding.span, predicates.into_values().collect());
        self.validate_explicit_parameters(environment, binding, ty, annotations, setup)?;
        Ok(())
    }

    fn select_monad_projection(
        &mut self,
        left: &Type,
        right: &Type,
        span: Span,
    ) -> Result<bool, Diagnostic> {
        let (
            Type::Named { name, arguments },
            Type::Named {
                name: expected_name,
                arguments: expected,
            },
        ) = (left, right)
        else {
            return Ok(false);
        };
        let ([inferred, payload], [selected, expected_payload]) =
            (arguments.as_slice(), expected.as_slice())
        else {
            return Ok(false);
        };
        if name != expected_name || projection_parts(name) != Some(("Core.Monad.Monad", "Action")) {
            return Ok(false);
        }
        // Select only freshly instantiated call evidence. Declared abstract
        // projections remain non-injective.
        if !matches!(inferred, Type::Variable(_))
            || self
                .explicit_type_scope
                .values()
                .any(|ty| self.resolve(ty) == *inferred)
        {
            return Ok(false);
        }
        let method_call = self
            .pending_trait_methods
            .iter()
            .any(|usage| usage.trait_name == "Core.Monad.Monad" && usage.self_type == *inferred);
        let bounded_call = self
            .monad_call_arguments
            .values()
            .any(|arguments| arguments.values().any(|argument| argument == inferred));
        let concrete_action = self.expand_projection(name, expected).is_some();
        let known_family = payload == expected_payload && self.knows_monad_family(selected);
        if !(concrete_action && (method_call || bounded_call) || known_family && method_call) {
            return Ok(false);
        }
        self.unify(inferred, selected, span)?;
        Ok(true)
    }

    pub(super) fn knows_monad_family(&self, target: &Type) -> bool {
        self.given_predicates.iter().any(|predicate| {
            predicate.trait_name == "Core.Monad.Monad"
                && self.resolve(&predicate.self_type) == *target
        }) || self
            .inferred_monad_targets
            .iter()
            .any(|ty| self.resolve(ty) == *target)
    }

    fn finish_projection_equalities(&mut self, start: usize) -> Result<(), Diagnostic> {
        let mut deferred = Vec::new();
        let equalities = self
            .projection_equalities
            .drain(start..)
            .collect::<Vec<_>>();
        // Result context can select a concrete family before its action
        // arguments are checked against that family.
        for (left, right, span) in &equalities {
            let left = self.resolve_type(left, true);
            let right = self.resolve_type(right, true);
            if left == right {
                continue;
            }
            if !self.select_monad_projection(&left, &right, *span)? {
                self.select_monad_projection(&right, &left, *span)?;
            }
        }
        for (left, right, span) in equalities.into_iter().rev() {
            let left = self.resolve(&left);
            let right = self.resolve(&right);
            if left == right {
                continue;
            }
            if is_projection(&left) || is_projection(&right) {
                let mut variables = BTreeSet::new();
                left.free_variables(&mut variables);
                right.free_variables(&mut variables);
                if variables
                    .iter()
                    .any(|id| self.numeric_constraints.contains_key(id))
                {
                    deferred.push((left, right, span));
                    continue;
                }
                return Err(self.error(
                    span,
                    format!("cannot prove associated type equality {left} = {right}"),
                ));
            }
            self.unify(&left, &right, span)?;
        }
        self.projection_equalities.extend(deferred);
        Ok(())
    }

    pub(super) fn finish_module_predicates(&mut self) -> Result<(), Diagnostic> {
        for obligation in std::mem::take(&mut self.obligations) {
            let predicate = self.resolve_predicate(&obligation.predicate);
            self.check_associated_equalities(&predicate, obligation.span)?;
            if !self.predicate_is_satisfied(&obligation.predicate, obligation.span)? {
                return Err(self.error(
                    obligation.span,
                    "ambiguous monomorphic trait constraint at module boundary",
                ));
            }
        }
        self.finish_projection_equalities(0)
    }

    pub(super) fn ensure_public_predicate(
        &self,
        predicate: &Predicate,
        span: Span,
    ) -> Result<(), Diagnostic> {
        if !self.traits[&predicate.trait_name].public {
            return Err(self.error(
                span,
                format!(
                    "public interface exposes private trait `{}`",
                    predicate.trait_name
                ),
            ));
        }
        for ty in predicate.types() {
            self.ensure_public_type(ty, span)?;
        }
        Ok(())
    }
}

fn same_trait_application(left: &Predicate, right: &Predicate) -> bool {
    left.trait_name == right.trait_name
        && left.self_type == right.self_type
        && left.arguments == right.arguments
}
