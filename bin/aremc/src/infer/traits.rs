//! Ordinary static traits. Concrete calls retain resolved method identities;
//! generic calls retain checker metadata for the future specialization backend.

use super::*;

pub(super) struct Obligation {
    pub predicate: Predicate,
    pub span: Span,
}

pub(super) fn projection_name(trait_name: &str, associated: &str) -> String {
    format!("@projection:{trait_name}::{associated}")
}

pub(super) fn projection_parts(name: &str) -> Option<(&str, &str)> {
    name.strip_prefix("@projection:")?.rsplit_once("::")
}

pub(super) fn is_projection(ty: &Type) -> bool {
    matches!(ty, Type::Named { name, .. } if projection_parts(name).is_some())
}

#[derive(Clone)]
pub(super) struct TypeAlias {
    pub parameters: Vec<u32>,
    pub value: Type,
}

pub(super) struct TraitInstance {
    pub(super) aliases: BTreeMap<String, TypeAlias>,
    methods: BTreeMap<String, MethodRef>,
}

pub(super) struct PendingMethod {
    trait_name: String,
    method: String,
    self_type: Type,
    template: Type,
    ty: Type,
    span: Span,
}

pub(super) fn expand_aliases(
    ty: &Type,
    aliases: &BTreeMap<String, TypeAlias>,
) -> Result<Type, String> {
    fn expand(
        ty: &Type,
        aliases: &BTreeMap<String, TypeAlias>,
        visiting: &mut BTreeSet<String>,
    ) -> Result<Type, String> {
        match ty {
            Type::Named { name, arguments } => {
                let arguments = arguments
                    .iter()
                    .map(|ty| expand(ty, aliases, visiting))
                    .collect::<Result<Vec<_>, _>>()?;
                if let Some(alias) = aliases.get(name) {
                    if !visiting.insert(name.clone()) {
                        return Err("cyclic associated type definitions are not supported".into());
                    }
                    let replacements = alias.parameters.iter().copied().zip(arguments).collect();
                    let result = expand(&alias.value.replace(&replacements), aliases, visiting);
                    visiting.remove(name);
                    result
                } else {
                    Ok(Type::Named {
                        name: name.clone(),
                        arguments,
                    })
                }
            }
            Type::Function(a, b) => Ok(Type::function(
                expand(a, aliases, visiting)?,
                expand(b, aliases, visiting)?,
            )),
            other => Ok(other.clone()),
        }
    }
    expand(ty, aliases, &mut BTreeSet::new())
}

impl Inferencer {
    pub(super) fn declare_trait(
        &mut self,
        declaration: &syntax::TraitDeclaration,
    ) -> Result<String, Diagnostic> {
        let name = self.qualified(&declaration.name);
        if self.traits.contains_key(&name) {
            return Err(self.error(declaration.span, "duplicate trait declaration"));
        }
        let old_scope = self.type_scope.clone();
        let self_name = format!("{name}.Self");
        let mut associated = BTreeMap::new();
        for (local, arity, span, is_self) in std::iter::once(("Self", 0, declaration.span, true))
            .chain(
                declaration
                    .associated
                    .iter()
                    .map(|item| (item.name.as_str(), item.parameters.len(), item.span, false)),
            )
        {
            if (!is_self && local == "Self") || associated.contains_key(local) {
                return Err(self.error(span, "duplicate or reserved associated type name"));
            }
            let canonical = format!("{name}.{local}");
            if self.types.contains_key(&canonical) {
                return Err(self.error(
                    span,
                    "associated type identity conflicts with an existing type",
                ));
            }
            let parameters = (0..arity)
                .map(|_| {
                    let Type::Variable(id) = self.fresh() else {
                        unreachable!()
                    };
                    id
                })
                .collect();
            self.types.insert(
                canonical.clone(),
                DefinedType {
                    public: declaration.public,
                    parameters,
                    constructors: Vec::new(),
                    rust: None,
                },
            );
            self.type_scope.insert(local.into(), canonical.clone());
            if local != "Self" {
                associated.insert(local.into(), canonical);
            }
        }
        if name == "Core.Monad.Monad"
            && (associated.len() != 1
                || associated
                    .get("Action")
                    .is_none_or(|name| self.types[name].parameters.len() != 1))
        {
            return Err(self.error(
                declaration.span,
                "Monad requires one unary associated Action type",
            ));
        }
        let mut methods = BTreeMap::new();
        for (method, signature) in &declaration.methods {
            let ty = self.annotation(signature, &mut AnnotationVariables::new())?;
            if !matches!(ty, Type::Function(..)) {
                return Err(self.error(signature.span, "static trait methods require function signatures (use Unit for nullary methods)"));
            }
            if methods.insert(method.clone(), ty).is_some() {
                return Err(self.error(signature.span, "duplicate trait method"));
            }
        }
        self.type_scope = old_scope;
        self.trait_scope
            .insert(declaration.name.clone(), name.clone());
        self.traits.insert(
            name.clone(),
            TraitDefinition {
                public: declaration.public,
                self_name,
                associated,
                methods,
            },
        );
        Ok(name)
    }

    pub(super) fn declare_implementation(
        &mut self,
        implementation: &syntax::Implementation,
        environment: &Environment,
    ) -> Result<(), Diagnostic> {
        let spelling = implementation.trait_path.join(".");
        let trait_name = self.trait_scope.get(&spelling).cloned().ok_or_else(|| {
            self.error(implementation.span, format!("unknown trait `{spelling}`"))
        })?;
        let definition = self.traits[&trait_name].clone();
        let family_style = definition.associated.len() == 1
            && definition
                .associated
                .values()
                .all(|name| self.types[name].parameters.len() == 1)
            && !definition
                .methods
                .values()
                .any(|ty| declarations::contains_named(ty, &definition.self_name));
        if trait_name == "Core.Monad.Monad"
            || (family_style && !implementation.parameters.is_empty())
        {
            return self.declare_family_implementation(implementation, environment);
        }
        if !implementation.parameters.is_empty() {
            return Err(self.error(
                implementation.span,
                "generic ordinary trait implementations are not supported yet",
            ));
        }
        let target_type =
            self.annotation(&implementation.target, &mut AnnotationVariables::new())?;
        let Type::Named {
            name: target,
            arguments,
        } = &target_type
        else {
            return Err(self.error(
                implementation.target.span,
                "implementation target must be a named type",
            ));
        };
        if !arguments.is_empty() {
            return Err(self.error(
                implementation.target.span,
                "specialized generic ordinary trait implementations are not supported yet",
            ));
        }
        let target = target.clone();
        let key = (trait_name.clone(), target.clone());
        if self.implemented_traits.contains(&key) {
            return Err(self.error(
                implementation.span,
                "overlapping implementation for this trait and type",
            ));
        }
        let old_scope = self.type_scope.clone();
        self.type_scope
            .insert("Self".into(), definition.self_name.clone());
        for (local, canonical) in &definition.associated {
            self.type_scope.insert(local.clone(), canonical.clone());
        }
        let mut aliases = BTreeMap::from([(
            definition.self_name.clone(),
            TypeAlias {
                parameters: Vec::new(),
                value: target_type,
            },
        )]);
        for binding in &implementation.associated {
            let canonical = definition.associated.get(&binding.name).ok_or_else(|| {
                self.error(
                    binding.span,
                    "implementation associated type does not match its trait",
                )
            })?;
            if aliases.contains_key(canonical) {
                return Err(self.error(binding.span, "duplicate implementation associated type"));
            }
            if binding.parameters.len() != self.types[canonical].parameters.len() {
                return Err(self.error(
                    binding.span,
                    "implementation associated type has incorrect parameter arity",
                ));
            }
            let mut variables = AnnotationVariables::new();
            let mut parameters = Vec::new();
            for parameter in &binding.parameters {
                let ty = self.fresh();
                let Type::Variable(id) = ty else {
                    unreachable!()
                };
                parameters.push(id);
                variables.insert(parameter.clone(), ty);
            }
            let value = self.annotation(&binding.value, &mut variables)?;
            if variables.len() != parameters.len() {
                return Err(self.error(
                    binding.value.span,
                    "undeclared type variable in associated type definition",
                ));
            }
            aliases.insert(canonical.clone(), TypeAlias { parameters, value });
        }
        if aliases.len() != definition.associated.len() + 1 {
            return Err(self.error(
                implementation.span,
                "missing trait implementation associated types",
            ));
        }
        for (name, alias) in &aliases {
            let ty = Type::Named {
                name: name.clone(),
                arguments: alias
                    .parameters
                    .iter()
                    .map(|id| Type::Variable(*id))
                    .collect(),
            };
            let expanded = expand_aliases(&ty, &aliases)
                .map_err(|message| self.error(implementation.span, message))?;
            if definition.public && self.types.get(&target).is_none_or(|ty| ty.public) {
                self.ensure_public_type(&expanded, implementation.span)?;
            }
        }
        let old_aliases = std::mem::replace(&mut self.associated_aliases, aliases.clone());
        let mut methods = BTreeMap::new();
        for method in &implementation.methods {
            if method.parameters.is_empty() && !is_function(&method.value) {
                return Err(self.error(method.span, "implementation methods currently require function parameters or a function literal"));
            }
            let template = definition
                .methods
                .get(&method.name)
                .ok_or_else(|| self.error(method.span, "method is not declared by the trait"))?;
            if methods.contains_key(&method.name) {
                return Err(self.error(method.span, "duplicate implementation method"));
            }
            let expected = expand_aliases(template, &aliases)
                .map_err(|message| self.error(method.span, message))?;
            let mut variables = BTreeSet::new();
            expected.free_variables(&mut variables);
            let expected = self.instantiate(&Scheme {
                variables,
                ty: expected,
                constructor: None,
                predicates: Vec::new(),
            });
            let mut variables = BTreeSet::new();
            expected.free_variables(&mut variables);
            let context = self.instantiate(&Scheme {
                variables,
                ty: expected.clone(),
                constructor: None,
                predicates: Vec::new(),
            });
            let actual = self.binding_expected(environment, method, Some(&context))?;
            if self
                .binding_predicates
                .get(&method.span)
                .is_some_and(|predicates| !predicates.is_empty())
            {
                return Err(self.error(
                    method.span,
                    "implementation method requires undeclared trait bounds",
                ));
            }
            let mut free = BTreeSet::new();
            expected.free_variables(&mut free);
            let skolems = free
                .into_iter()
                .map(|id| {
                    (
                        id,
                        Type::named(&format!("@rigid_{}_{}", method.span.start, id)),
                    )
                })
                .collect();
            let saved = self.substitutions.clone();
            let saved_numbers = self.numeric_constraints.clone();
            let validation = self.unify(&actual, &expected.replace(&skolems), method.span);
            let captures_valid = environment.values().all(|scheme| {
                let mut free = BTreeSet::new();
                scheme.ty.free_variables(&mut free);
                free.difference(&scheme.variables)
                    .all(|id| !declarations::has_rigid(&self.resolve(&Type::Variable(*id))))
            });
            self.substitutions = saved;
            self.numeric_constraints = saved_numbers;
            validation?;
            if !captures_valid {
                return Err(self.error(
                    method.span,
                    "generic implementation cannot constrain captured monomorphic values",
                ));
            }
            // Commit concrete signature information (not skolems), including
            // numeric widths, to the body types used by executable lowering.
            self.unify(&actual, &expected, method.span)?;
            methods.insert(
                method.name.clone(),
                MethodRef {
                    module: self.module_path.clone(),
                    span: method.span,
                },
            );
        }
        if methods.len() != definition.methods.len() {
            return Err(self.error(implementation.span, "missing trait implementation methods"));
        }
        self.type_scope = old_scope;
        self.associated_aliases = old_aliases;
        self.implemented_traits.insert(key.clone());
        self.trait_instances
            .insert(key, TraitInstance { aliases, methods });
        Ok(())
    }

    pub(super) fn trait_method(&mut self, path: &[String], span: Span) -> Result<Type, Diagnostic> {
        let (method, prefix) = path.split_last().expect("nonempty name path");
        let Some(trait_name) = self.trait_scope.get(&prefix.join(".")).cloned() else {
            return Err(self.error(span, format!("unbound value `{}`", path.join("."))));
        };
        let definition = self.traits[&trait_name].clone();
        let template = definition.methods.get(method).ok_or_else(|| {
            self.error(
                span,
                format!("trait `{}` has no method `{method}`", prefix.join(".")),
            )
        })?;
        let mut variables = BTreeSet::new();
        template.free_variables(&mut variables);
        let template = self.instantiate(&Scheme {
            variables,
            ty: template.clone(),
            constructor: None,
            predicates: Vec::new(),
        });
        let self_type = self.fresh();
        fn abstract_type(
            ty: &Type,
            definition: &TraitDefinition,
            trait_name: &str,
            self_type: &Type,
        ) -> Type {
            match ty {
                Type::Named { name, .. } if name == &definition.self_name => self_type.clone(),
                Type::Named { name, arguments } => {
                    let arguments = arguments
                        .iter()
                        .map(|ty| abstract_type(ty, definition, trait_name, self_type))
                        .collect::<Vec<_>>();
                    if let Some((local, _)) = definition
                        .associated
                        .iter()
                        .find(|(_, canonical)| *canonical == name)
                    {
                        Type::Named {
                            name: projection_name(trait_name, local),
                            arguments: std::iter::once(self_type.clone())
                                .chain(arguments)
                                .collect(),
                        }
                    } else {
                        Type::Named {
                            name: name.clone(),
                            arguments,
                        }
                    }
                }
                Type::Function(a, b) => Type::function(
                    abstract_type(a, definition, trait_name, self_type),
                    abstract_type(b, definition, trait_name, self_type),
                ),
                other => other.clone(),
            }
        }
        let ty = abstract_type(&template, &definition, &trait_name, &self_type);
        self.obligations.push(Obligation {
            predicate: Predicate {
                trait_name: trait_name.clone(),
                self_type: self_type.clone(),
            },
            span,
        });
        self.pending_trait_methods.push(PendingMethod {
            trait_name,
            method: method.clone(),
            self_type,
            template,
            ty: ty.clone(),
            span,
        });
        Ok(ty)
    }

    pub(super) fn finish_trait_methods(&mut self, start: usize) -> Result<(), Diagnostic> {
        let pending: Vec<_> = self.pending_trait_methods.drain(start..).collect();
        for usage in pending {
            let self_type = self.resolve(&usage.self_type);
            let mut variables = BTreeSet::new();
            self_type.free_variables(&mut variables);
            if !variables.is_empty() {
                self.generic_trait_methods.insert(
                    usage.span,
                    GenericTraitMethod {
                        trait_name: usage.trait_name.clone(),
                        method: usage.method.clone(),
                        self_type,
                    },
                );
                self.deferred_trait_methods.push(usage);
                continue;
            }
            let Type::Named { name, .. } = self_type else {
                return Err(self.error(
                    usage.span,
                    "trait method dispatch requires a named Self type",
                ));
            };
            let instance = self
                .trait_instances
                .get(&(usage.trait_name.clone(), name.clone()))
                .ok_or_else(|| {
                    self.error(
                        usage.span,
                        format!("no implementation of `{}` for `{name}`", usage.trait_name),
                    )
                })?;
            let expected = expand_aliases(&usage.template, &instance.aliases)
                .map_err(|message| self.error(usage.span, message))?;
            let method = instance.methods[&usage.method].clone();
            self.unify(&usage.ty, &expected, usage.span)?;
            self.generic_trait_methods.remove(&usage.span);
            self.trait_methods.insert(usage.span, method);
        }
        Ok(())
    }

    pub(super) fn finish_deferred_trait_methods(&mut self) -> Result<(), Diagnostic> {
        // An enclosing binding can supply concrete information after a local
        // helper was generalized. Only truly generic dispatch remains deferred.
        self.pending_trait_methods
            .append(&mut self.deferred_trait_methods);
        self.finish_trait_methods(0)?;
        self.deferred_trait_methods.clear();
        Ok(())
    }
}
