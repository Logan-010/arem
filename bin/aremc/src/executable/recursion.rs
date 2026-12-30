//! Typed factory functions tie recursive references without Rc cycles, mutable
//! cells, erased values, or executing a source function during specialization.
//!
//! A single `let rec` and a `let rec ... and ...` group both lower to free
//! factory functions that receive their free values as parameters. A group
//! shares one capture set across all members so that sibling calls pass the
//! same values through, while each member's body sees the whole group in scope
//! and resolves siblings (and itself) to their factories.

use super::*;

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
}

impl RecursiveFunction {
    pub fn construct(&self, generator: &Generator<'_>) -> String {
        let captures = self
            .captures
            .keys()
            .map(|name| {
                if self.once || Generator::native_copy(&self.captures[name]) {
                    generator.value_place(name)
                } else {
                    format!("&({})", generator.value_place(name))
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        format!("{}({captures})", self.name)
    }
}

impl Generator<'_> {
    /// Emit one recursive factory function body.
    ///
    /// `function` is already constructed (name, concrete type, shared capture
    /// set, and `once` flag); this renders the `fn` definition, installing the
    /// per-member capture aliases for the duration of the body only. The caller
    /// supplies the body environment, which determines which names resolve to
    /// factories: the binding's own name for a single `let rec`, or the whole
    /// group for a mutual chain.
    pub(super) fn emit_recursive(
        &mut self,
        module: &PathBuf,
        binding: &Binding,
        substitutions: &Substitutions,
        function: &RecursiveFunction,
        environment: &Environment,
    ) -> Result<String, ProjectError> {
        let span = binding.span;
        // The factory's own signature is rendered in `'env`, so the lifetime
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
        let native = self.native(module, span, &function.ty)?;
        let parameters = function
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
            .collect::<Result<Vec<_>, _>>()?
            .join(", ");
        let body = if binding.parameters.is_empty() {
            self.expression(module, &binding.value, environment, substitutions)?
        } else {
            self.closure(
                module,
                &binding.parameters,
                &binding.value,
                environment,
                substitutions,
                &function.ty,
            )?
        };
        self.lifetime = saved_lifetime;
        self.named_lifetimes = saved_names;
        self.value_aliases = saved_aliases;
        let code = format!(
            "#[allow(unused_variables, unused_braces, unused_parens)]\nfn {}<'env>({}) -> {} {{ {} }}\n",
            function.name, parameters, native, body
        );
        Ok(self.mark(module, binding.span, code))
    }
    pub(super) fn recursive_function(
        &mut self,
        definition: &Definition,
        substitutions: &Substitutions,
        ty: &Type,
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
        if let Some(function) = self.recursive_functions.get(&key) {
            return Ok(function.construct(self));
        }

        let name = format!("__arem_recursive_{}", self.next);
        self.next += 1;
        let once = ty.callable_parts().is_some_and(|(_, _, once)| once);
        let function = Rc::new(RecursiveFunction {
            name: name.clone(),
            ty: ty.clone(),
            captures,
            once,
        });
        // Register before emitting so nested specialization can observe the
        // factory's captures; the slot is reserved for the definition text.
        self.recursive_functions.insert(key, function.clone());
        let slot = self.recursive_definitions.len();
        self.recursive_definitions.push(String::new());

        // The recursive name resolves to this concrete factory, not to another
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
        Ok(function.construct(self))
    }
    /// Lower a `let rec a ... and b ...` group to sibling factory functions.
    ///
    /// Members bypass the specialization path: they are entered as
    /// `Symbol::Recursive` factories with concrete types and a capture set
    /// shared by the whole group, so a sibling call passes exactly the values
    /// the callee expects. Returns one factory per member, in group order.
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
        // excluded, so mutual references resolve to the group's factories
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
        // Pre-create every factory so bodies can reference one another.
        let functions: Vec<Rc<RecursiveFunction>> = bindings
            .iter()
            .zip(&types)
            .map(|(_binding, ty)| {
                let name = format!("__arem_recursive_{}", self.next);
                self.next += 1;
                let once = ty.callable_parts().is_some_and(|(_, _, once)| once);
                Rc::new(RecursiveFunction {
                    name,
                    ty: ty.clone(),
                    captures: captures.clone(),
                    once,
                })
            })
            .collect();
        // The whole group is in scope for every member body.
        let mut body_environment = environment.clone();
        for (binding, function) in bindings.iter().zip(&functions) {
            body_environment.insert(binding.name.clone(), Symbol::Recursive(function.clone()));
        }
        for (binding, function) in bindings.iter().zip(&functions) {
            let definition =
                self.emit_recursive(module, binding, substitutions, function, &body_environment)?;
            self.recursive_definitions.push(definition);
        }
        Ok(functions)
    }
}
