//! Module-level checking: declarations, bindings, and imports in order.

use super::*;

impl Inferencer {
    pub(super) fn module(
        &mut self,
        module: &Module,
        imports: &Imports,
        type_imports: &BTreeMap<Vec<String>, BTreeMap<String, String>>,
        trait_imports: &BTreeMap<Vec<String>, BTreeMap<String, String>>,
        entry: bool,
    ) -> Result<(CheckedModule, Environment), Diagnostic> {
        let mut environment = Environment::new();
        self.type_scope.clear();
        self.trait_scope.clear();
        self.macros.clear();
        let mut exports = Environment::new();
        let mut type_exports = BTreeMap::new();
        let mut trait_exports = BTreeMap::new();
        let mut bindings = Vec::new();
        let mut strict_values = Vec::new();
        let mut import_values = BTreeMap::new();
        let mut owners = BTreeMap::new();
        let mut opened = BTreeSet::new();
        let mut tests = BTreeSet::new();
        for (index, item) in module.items.iter().enumerate() {
            match item {
                Item::Open { .. } | Item::Unopen { .. } => {
                    let (public, path, selectors, span, hide) = match item {
                        Item::Open {
                            rust: true, span, ..
                        } => {
                            return Err(self.error(
                                *span,
                                "Rust imports and foreign-call checking are not implemented yet",
                            ));
                        }
                        Item::Open {
                            public,
                            path,
                            selectors,
                            span,
                            ..
                        } => (*public, path, selectors, span, false),
                        Item::Unopen {
                            path,
                            selectors,
                            span,
                        } => (false, path, selectors, span, true),
                        _ => unreachable!(),
                    };
                    if hide && index == 0 && path == &["Core", "Prelude"] && selectors.is_none() {
                        import_values.insert(*span, BTreeSet::new());
                        continue;
                    }
                    if hide && !opened.contains(path) {
                        return Err(self.error(
                            *span,
                            format!("module `{}` has not been opened", path.join(".")),
                        ));
                    }
                    if !hide {
                        opened.insert(path.clone());
                    }
                    let imported = imports.get(path).ok_or_else(|| {
                        self.error(
                            *span,
                            format!("module `{}` has not been opened", path.join(".")),
                        )
                    })?;
                    let selected = self.select_imports(
                        path,
                        selectors.as_deref(),
                        imported,
                        &type_imports[path],
                        &trait_imports[path],
                        *span,
                    )?;
                    if public {
                        // Traits never join a re-export surface. An explicit
                        // selector naming a trait is an error; a whole-module
                        // re-export simply leaves traits behind.
                        if selectors.is_some()
                            && let Some(trait_name) = selected.traits.iter().next()
                        {
                            return Err(self.error(
                                *span,
                                format!(
                                    "re-exports cannot carry trait `{trait_name}`; traits are not re-exported"
                                ),
                            ));
                        }
                        for name in &selected.types {
                            type_exports.insert(name.clone(), type_imports[path][name].clone());
                        }
                        for name in &selected.values {
                            exports.insert(name.clone(), imported[name].clone());
                        }
                    }
                    let prefix = path.join(".");
                    for (name, target) in &type_imports[path] {
                        if !hide {
                            self.type_scope
                                .insert(format!("{prefix}.{name}"), target.clone());
                        }
                        if selected.types.contains(name) {
                            imports::update_scope(
                                &mut self.type_scope,
                                &mut owners,
                                1,
                                path,
                                name,
                                target,
                                hide,
                            );
                        }
                    }
                    for (name, target) in &trait_imports[path] {
                        if !hide {
                            self.trait_scope
                                .insert(format!("{prefix}.{name}"), target.clone());
                        }
                        if selected.traits.contains(name) {
                            imports::update_scope(
                                &mut self.trait_scope,
                                &mut owners,
                                2,
                                path,
                                name,
                                target,
                                hide,
                            );
                        }
                    }
                    let mut changed = BTreeSet::new();
                    for (name, scheme) in imported {
                        if !hide {
                            environment.insert(format!("{prefix}.{name}"), scheme.clone());
                            if let Some(short) = crate::stdlib::short_value_qualifier(path) {
                                environment.insert(format!("{short}.{name}"), scheme.clone());
                            }
                        }
                        if selected.values.contains(name)
                            && imports::update_scope(
                                &mut environment,
                                &mut owners,
                                0,
                                path,
                                name,
                                scheme,
                                hide,
                            )
                        {
                            changed.insert(name.clone());
                        }
                    }
                    import_values.insert(*span, changed);
                }
                Item::Let(values) => {
                    // A `let rec` group is checked as a whole so members may
                    // reference one another; each member then joins the module
                    // exactly like a single binding.
                    self.binding_group(&environment, values)?;
                    for binding in values {
                        let ty = self.binding_types[&binding.span].clone();
                        if entry && binding.name == "main" {
                            if !binding.parameters.is_empty() {
                                return Err(self.error(
                                    binding.span,
                                    "main must be an IO<Unit> action binding, not a function",
                                ));
                            }
                            self.unify(
                                &ty,
                                &Type::Named {
                                    name: "Core.IO.IO".into(),
                                    arguments: vec![Type::named("Unit")],
                                },
                                binding.span,
                            )?;
                        }
                        let runtime_selected = self.runtime_selected_value_binding(binding, &ty);
                        let scheme =
                            self.generalize_binding(&environment, &ty, binding, runtime_selected);
                        // A runtime-selected callable value has one storage
                        // type too, so it must resolve to a concrete type by
                        // the end of the module.
                        if scheme.ty.callable_parts().is_none() || runtime_selected {
                            strict_values.push((binding.span, scheme.ty.clone()));
                        }
                        bindings.push(CheckedBinding {
                            public: binding.public,
                            name: binding.name.clone(),
                            ty: scheme.ty.clone(),
                            predicates: scheme.predicates.clone(),
                            outlives: self
                                .binding_outlives
                                .remove(&binding.span)
                                .unwrap_or_default(),
                            span: binding.span,
                        });
                        if binding.public {
                            exports.insert(binding.name.clone(), scheme.clone());
                        } else {
                            exports.remove(&binding.name);
                        }
                        environment.insert(binding.name.clone(), scheme);
                        owners.remove(&(0, binding.name.clone()));
                    }
                }
                Item::Type(declaration) => {
                    self.declare_type(
                        declaration,
                        &mut environment,
                        &mut exports,
                        &mut type_exports,
                    )?;
                    owners.remove(&(1, declaration.name.clone()));
                    for constructor in &declaration.constructors {
                        owners.remove(&(0, constructor.name.clone()));
                    }
                }
                Item::Test(test) => {
                    if !tests.insert(&test.name) {
                        return Err(
                            self.error(test.span, format!("duplicate test `{}`", test.name))
                        );
                    }
                    let ty = self.expression(
                        &environment,
                        &test.body,
                        &mut AnnotationVariables::default(),
                    )?;
                    let unit = Type::named("Unit");
                    let expected = if matches!(self.resolve(&ty), Type::Named { name, .. } if name == crate::stdlib::IO_TYPE)
                    {
                        Type::Named {
                            name: crate::stdlib::IO_TYPE.into(),
                            arguments: vec![unit],
                        }
                    } else {
                        unit
                    };
                    self.unify(&ty, &expected, test.body.span)
                        .map_err(|error| {
                            self.error(
                                test.body.span,
                                format!(
                                    "test body must return Unit or IO<Unit>: {}",
                                    error.message
                                ),
                            )
                        })?;
                }
                Item::Foreign(declaration) => {
                    let (ty, predicates) = self.declare_foreign(declaration)?;
                    self.binding_types.insert(declaration.span, ty.clone());
                    let mut scheme = self
                        .generalize(&environment, &ty)
                        .defined_at(self.location(declaration.name_span));
                    scheme.predicates = predicates.clone();
                    bindings.push(CheckedBinding {
                        public: declaration.public,
                        name: declaration.name.clone(),
                        ty,
                        predicates,
                        outlives: Vec::new(),
                        span: declaration.span,
                    });
                    environment.insert(declaration.name.clone(), scheme.clone());
                    owners.remove(&(0, declaration.name.clone()));
                    if declaration.public {
                        exports.insert(declaration.name.clone(), scheme);
                    } else {
                        exports.remove(&declaration.name);
                    }
                }
                Item::ForeignMacro(declaration) => {
                    super::declarations::validate_rust_path(&declaration.rust)
                        .map_err(|message| self.error(declaration.span, message))?;
                    if environment.contains_key(&declaration.name) {
                        return Err(self.error(
                            declaration.span,
                            format!(
                                "foreign macro `{}` shadows a name already in scope",
                                declaration.name
                            ),
                        ));
                    }
                    if self
                        .macros
                        .insert(declaration.name.clone(), declaration.pure)
                        .is_some()
                    {
                        return Err(self.error(
                            declaration.span,
                            format!("duplicate foreign macro `{}`", declaration.name),
                        ));
                    }
                }
                Item::Trait(declaration) => {
                    let name = self.declare_trait(declaration)?;
                    owners.remove(&(2, declaration.name.clone()));
                    if declaration.public {
                        trait_exports.insert(declaration.name.clone(), name);
                    }
                }
                Item::Impl(implementation) => {
                    self.declare_implementation(implementation, &environment)?
                }
            }
        }
        self.finish_numbers()?;
        self.finish_deferred_trait_methods()?;
        self.finish_module_predicates()?;
        self.finish_matches()?;
        for (span, ty) in strict_values {
            let mut variables = BTreeSet::new();
            self.resolve(&ty).free_variables(&mut variables);
            if !variables.is_empty() {
                return Err(self.error(
                    span,
                    "strict top-level values must have one concrete type; annotate the value or use a function to construct it",
                ));
            }
        }
        for binding in &mut bindings {
            binding.ty = self.resolve(&binding.ty);
            for (longer, shorter) in &mut binding.outlives {
                *longer = self.resolve(longer);
                *shorter = self.resolve(shorter);
            }
            let mut predicates = Vec::new();
            for predicate in &binding.predicates {
                let predicate = self.resolve_predicate(predicate);
                if !self.predicate_is_satisfied(&predicate, binding.span)? {
                    predicates.push(predicate);
                }
            }
            binding.predicates = predicates;
            if binding.public {
                self.ensure_public_type(&binding.ty, binding.span)?;
                for predicate in &binding.predicates {
                    self.ensure_public_predicate(predicate, binding.span)?;
                }
            }
        }
        for item in &module.items {
            match item {
                Item::Type(declaration) if declaration.public && !declaration.opaque => {
                    let definition = &self.types[&self.type_names[&declaration.span]];
                    // Record fields deliberately may carry private named types.
                    // Exporting the record does not export those names; ordinary
                    // public binding signatures still follow visibility checks.
                    for constructor in &definition.constructors {
                        if let Some(payload) = &constructor.payload {
                            self.ensure_public_type(payload, declaration.span)?;
                        }
                    }
                }
                Item::Trait(declaration) if declaration.public => {
                    for ty in self.traits[&trait_exports[&declaration.name]]
                        .methods
                        .values()
                    {
                        self.ensure_public_type(ty, declaration.span)?;
                    }
                }
                _ => {}
            }
        }
        let expression_types = std::mem::take(&mut self.expression_types)
            .into_iter()
            .map(|(span, ty)| (span, self.resolve(&ty)))
            .collect();
        let binding_types = std::mem::take(&mut self.binding_types)
            .into_iter()
            .map(|(span, ty)| (span, self.resolve(&ty)))
            .collect();
        let monad_call_arguments = std::mem::take(&mut self.monad_call_arguments)
            .into_iter()
            .map(|(span, arguments)| {
                (
                    span,
                    arguments
                        .into_iter()
                        .map(|(id, argument)| (id, self.resolve(&argument)))
                        .collect(),
                )
            })
            .collect();
        let checked_patterns = std::mem::take(&mut self.checked_patterns)
            .into_iter()
            .map(|(span, pattern)| (span, pattern.resolve(self)))
            .collect();
        self.binding_predicates.clear();
        Ok((
            CheckedModule {
                import_values,
                bindings,
                expression_types,
                binding_types,
                references: std::mem::take(&mut self.references),
                checked_patterns,
                unsafe_scopes: std::mem::take(&mut self.unsafe_scopes),
                async_captures: std::mem::take(&mut self.async_captures)
                    .into_iter()
                    .map(|(span, captures)| {
                        (
                            span,
                            captures
                                .into_iter()
                                .map(|(name, ty)| (name, self.resolve(&ty)))
                                .collect(),
                        )
                    })
                    .collect(),
                types: self.types.clone(),
                type_exports,
                type_names: std::mem::take(&mut self.type_names),
                trait_exports,
                bind_methods: std::mem::take(&mut self.bind_methods),
                trait_methods: std::mem::take(&mut self.trait_methods),
                trait_method_locations: self.trait_method_locations.clone(),
                generic_trait_methods: std::mem::take(&mut self.generic_trait_methods),
                traits: self.traits.clone(),
                trait_instances: self.trait_instances.clone(),
                monad_call_arguments,
            },
            exports,
        ))
    }
}
