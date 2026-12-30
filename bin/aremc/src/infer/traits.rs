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

pub(crate) fn monad_action_parts(ty: &Type) -> Option<(&Type, &Type)> {
    let Type::Named { name, arguments } = ty else {
        return None;
    };
    let [target, payload] = arguments.as_slice() else {
        return None;
    };
    (projection_parts(name) == Some(("Core.Monad.Monad", "Action"))).then_some((target, payload))
}

pub(crate) fn supported_trait_target(trait_name: &str, arguments: &[Type]) -> bool {
    if trait_name == "Core.Monad.Monad" {
        !arguments.is_empty()
    } else {
        arguments.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeAlias {
    pub parameters: Vec<u32>,
    pub value: Type,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TraitInstance {
    pub aliases: BTreeMap<String, TypeAlias>,
    pub methods: BTreeMap<String, MethodRef>,
    pub foreign: bool,
    pub module: PathBuf,
    pub span: Span,
}

impl TraitInstance {
    pub(super) fn expand_for_target(
        &self,
        ty: &Type,
        definition: &TraitDefinition,
        target_arguments: &[Type],
    ) -> Result<Type, String> {
        let mut expanded = expand_aliases(ty, &self.aliases)?;
        if !target_arguments.is_empty()
            && let Type::Named { arguments, .. } = &self.aliases[&definition.self_name].value
        {
            let replacements = arguments
                .iter()
                .zip(target_arguments)
                .filter_map(|(parameter, actual)| match parameter {
                    Type::Variable(id) => Some((*id, actual.clone())),
                    _ => None,
                })
                .collect();
            expanded = expanded.replace(&replacements);
        }
        Ok(expanded)
    }
}

const NORMALIZATION_LIMIT: usize = 128;

/// Normalize projections after executable specialization, without assuming that
/// associated types are injective or reconstructing their arguments from outputs.
pub fn normalize_type(
    ty: &Type,
    traits: &BTreeMap<String, TraitDefinition>,
    instances: &BTreeMap<(String, String, Vec<Type>), TraitInstance>,
) -> Result<Type, String> {
    fn normalize(
        ty: &Type,
        traits: &BTreeMap<String, TraitDefinition>,
        instances: &BTreeMap<(String, String, Vec<Type>), TraitInstance>,
        depth: usize,
        visiting: &mut BTreeSet<Type>,
    ) -> Result<Type, String> {
        match ty {
            Type::Named { name, arguments } => {
                let arguments = arguments
                    .iter()
                    .map(|ty| normalize(ty, traits, instances, depth, visiting))
                    .collect::<Result<Vec<_>, _>>()?;
                if let Some((trait_name, associated)) = projection_parts(name)
                    && let Some(Type::Named {
                        name: target,
                        arguments: target_args,
                    }) = arguments.first()
                    && supported_trait_target(trait_name, target_args)
                    && let Some(definition) = traits.get(trait_name)
                    && arguments.len() > definition.parameters.len()
                    && let Some(instance) = instances.get(&(
                        trait_name.into(),
                        target.clone(),
                        arguments[1..1 + definition.parameters.len()].to_vec(),
                    ))
                {
                    let projection = Type::Named {
                        name: name.clone(),
                        arguments: arguments.clone(),
                    };
                    if !visiting.insert(projection.clone()) {
                        return Err(format!("cyclic associated projection `{projection}`"));
                    }
                    if depth >= NORMALIZATION_LIMIT {
                        return Err(format!(
                            "associated projection normalization limit exceeded at `{projection}`"
                        ));
                    }
                    let canonical = traits
                        .get(trait_name)
                        .and_then(|definition| definition.associated.get(associated))
                        .ok_or_else(|| "unknown checked associated projection".to_owned())?;
                    let expanded = instance.expand_for_target(
                        &Type::Named {
                            name: canonical.clone(),
                            arguments: arguments[1 + definition.parameters.len()..].to_vec(),
                        },
                        definition,
                        target_args,
                    )?;
                    let result = normalize(&expanded, traits, instances, depth + 1, visiting);
                    visiting.remove(&projection);
                    return result;
                }
                Ok(Type::Named {
                    name: name.clone(),
                    arguments,
                })
            }
            Type::Function(a, b) => Ok(Type::function(
                normalize(a, traits, instances, depth, visiting)?,
                normalize(b, traits, instances, depth, visiting)?,
            )),
            other => Ok(other.clone()),
        }
    }
    normalize(ty, traits, instances, 0, &mut BTreeSet::new())
}

pub(super) struct PendingMethod {
    pub(super) trait_name: String,
    method: String,
    pub(super) self_type: Type,
    arguments: Vec<Type>,
    template: Type,
    ty: Type,
    span: Span,
}

pub(crate) fn expand_aliases(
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
                    if visiting.contains(name) {
                        return Err("cyclic associated type definitions are not supported".into());
                    }
                    if visiting.len() >= NORMALIZATION_LIMIT {
                        return Err(format!(
                            "associated type expansion limit exceeded at `{name}`"
                        ));
                    }
                    visiting.insert(name.clone());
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
        let mut trait_variables = AnnotationVariables::new();
        let mut trait_parameters = Vec::new();
        for parameter in &declaration.parameters {
            let ty = self.fresh();
            let Type::Variable(id) = ty else {
                unreachable!()
            };
            trait_parameters.push(id);
            trait_variables.insert(parameter.clone(), ty);
        }
        if let Some(path) = &declaration.rust {
            if declaration
                .associated
                .iter()
                .any(|item| !item.parameters.is_empty())
            {
                return Err(self.error(declaration.span, "foreign generic associated types require a later bridge design; ordinary Arem GATs remain supported"));
            }
            declarations::validate_rust_path(path)
                .map_err(|message| self.error(declaration.span, message))?;
            if !(path.starts_with("core::")
                || path.starts_with("std::")
                || (declaration.methods.is_empty()
                    && declaration.associated.is_empty()
                    && declaration.parameters.is_empty()))
            {
                return Err(self.error(declaration.span, "external Rust trait bridges can currently be used only as bounds, without methods, type parameters, or associated types"));
            }
        }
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
                    lifetime_count: 0,
                    outlives: Vec::new(),
                    constructors: Vec::new(),
                    fields: None,
                    opaque: true,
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
        let mut rust_methods = BTreeMap::new();
        for (method, signature) in &declaration.methods {
            let ty = self.annotation(signature, &mut trait_variables.clone())?;
            let mut borrowed = Vec::new();
            let mut part = &ty;
            while let Some((argument, result, _)) = part.callable_parts() {
                borrowed.push(matches!(argument, Type::Named { name, .. } if name == "@ref"));
                part = result;
            }
            if declaration.rust.is_some() {
                if matches!(part, Type::Named { name, .. } if name == "@ref") {
                    return Err(self.error(
                        signature.span,
                        "borrowed Rust bridge results are not supported; return an owned value",
                    ));
                }
                let rust_name = declaration
                    .method_rust
                    .iter()
                    .find(|(name, _)| name == method)
                    .map_or(method.as_str(), |(_, name)| name.as_str());
                if rust_name.contains("::") {
                    return Err(self.error(
                        signature.span,
                        "Rust method mappings must be single identifiers",
                    ));
                }
                declarations::validate_rust_path(rust_name)
                    .map_err(|message| self.error(signature.span, message))?;
                let nullary = ty.callable_parts().is_some_and(|(argument, result, _)| {
                    *argument == Type::named("Unit") && result.callable_parts().is_none()
                });
                rust_methods.insert(
                    method.clone(),
                    RustMethod {
                        name: rust_name.into(),
                        borrowed,
                        nullary,
                    },
                );
            }
            if ty.callable_parts().is_none() {
                return Err(self.error(signature.span, "static trait methods require function signatures (use Unit for nullary methods)"));
            }
            if methods.insert(method.clone(), ty).is_some() {
                return Err(self.error(signature.span, "duplicate trait method"));
            }
        }
        self.type_scope = old_scope;
        self.trait_scope
            .insert(declaration.name.clone(), name.clone());
        self.trait_definitions
            .insert(name.clone(), self.location(declaration.span));
        self.trait_method_locations.insert(
            name.clone(),
            declaration
                .methods
                .iter()
                .map(|(name, signature)| (name.clone(), self.location(signature.span)))
                .collect(),
        );
        self.traits.insert(
            name.clone(),
            TraitDefinition {
                public: declaration.public,
                self_name,
                parameters: trait_parameters,
                rust: declaration.rust.clone(),
                rust_methods,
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
        if implementation.foreign != definition.rust.is_some() {
            return Err(self.error(
                implementation.span,
                "Rust trait evidence requires foreign impl; source traits require ordinary impl",
            ));
        }
        if implementation.trait_arguments.len() != definition.parameters.len() {
            return Err(self.error(
                implementation.span,
                format!(
                    "trait expects {} type argument(s)",
                    definition.parameters.len()
                ),
            ));
        }
        let mut argument_variables = AnnotationVariables::new();
        let trait_arguments = implementation
            .trait_arguments
            .iter()
            .map(|ty| self.annotation(ty, &mut argument_variables))
            .collect::<Result<Vec<_>, _>>()?;
        if !argument_variables.is_empty() {
            return Err(self.error(
                implementation.span,
                "trait implementation arguments must be concrete",
            ));
        }
        let family_style = definition.parameters.is_empty()
            && definition.associated.len() == 1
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
        let key = (trait_name.clone(), target.clone(), trait_arguments.clone());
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
        if implementation.foreign {
            let replacements = definition
                .parameters
                .iter()
                .copied()
                .zip(trait_arguments.iter().cloned())
                .collect();
            for signature in definition.methods.values() {
                let signature = expand_aliases(&signature.replace(&replacements), &aliases)
                    .map_err(|message| self.error(implementation.span, message))?;
                let mut result = &signature;
                while let Some((_, following, _)) = result.callable_parts() {
                    result = following;
                }
                if matches!(result, Type::Named { name, .. } if name == "@ref") {
                    return Err(self.error(
                        implementation.span,
                        "borrowed Rust bridge results are not supported",
                    ));
                }
            }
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
            let replacements = definition
                .parameters
                .iter()
                .copied()
                .zip(trait_arguments.iter().cloned())
                .collect();
            let expected = expand_aliases(&template.replace(&replacements), &aliases)
                .map_err(|message| self.error(method.span, message))?;
            let mut variables = BTreeSet::new();
            expected.free_variables(&mut variables);
            let expected = self.instantiate(&Scheme {
                variables,
                ty: expected,
                constructor: None,
                predicates: Vec::new(),
                definition: None,
            });
            let mut variables = BTreeSet::new();
            expected.free_variables(&mut variables);
            let context = self.instantiate(&Scheme {
                variables,
                ty: expected.clone(),
                constructor: None,
                predicates: Vec::new(),
                definition: None,
            });
            if !method.outlives.is_empty() {
                return Err(self.error(
                    method.span,
                    "trait implementation methods cannot add outlives bounds",
                ));
            }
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
        if implementation.foreign && !methods.is_empty() {
            return Err(self.error(
                implementation.span,
                "foreign impl contains associated type evidence, not Arem method bodies",
            ));
        }
        if !implementation.foreign && methods.len() != definition.methods.len() {
            return Err(self.error(implementation.span, "missing trait implementation methods"));
        }
        self.type_scope = old_scope;
        self.associated_aliases = old_aliases;
        self.implemented_traits.insert(key.clone());
        self.trait_instances.insert(
            key,
            TraitInstance {
                aliases,
                methods,
                foreign: implementation.foreign,
                module: self.module_path.clone(),
                span: implementation.span,
            },
        );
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
        variables.extend(definition.parameters.iter().copied());
        let replacements: BTreeMap<_, _> =
            variables.into_iter().map(|id| (id, self.fresh())).collect();
        let arguments = definition
            .parameters
            .iter()
            .map(|id| replacements[id].clone())
            .collect::<Vec<_>>();
        let template = template.replace(&replacements);
        let self_type = self.fresh();
        fn abstract_type(
            ty: &Type,
            definition: &TraitDefinition,
            trait_name: &str,
            trait_arguments: &[Type],
            self_type: &Type,
        ) -> Type {
            match ty {
                Type::Named { name, .. } if name == &definition.self_name => self_type.clone(),
                Type::Named { name, arguments } => {
                    let arguments = arguments
                        .iter()
                        .map(|ty| {
                            abstract_type(ty, definition, trait_name, trait_arguments, self_type)
                        })
                        .collect::<Vec<_>>();
                    if let Some((local, _)) = definition
                        .associated
                        .iter()
                        .find(|(_, canonical)| *canonical == name)
                    {
                        Type::Named {
                            name: projection_name(trait_name, local),
                            arguments: std::iter::once(self_type.clone())
                                .chain(trait_arguments.iter().cloned())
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
                    abstract_type(a, definition, trait_name, trait_arguments, self_type),
                    abstract_type(b, definition, trait_name, trait_arguments, self_type),
                ),
                other => other.clone(),
            }
        }
        let ty = abstract_type(&template, &definition, &trait_name, &arguments, &self_type);
        self.obligations.push(Obligation {
            predicate: Predicate {
                trait_name: trait_name.clone(),
                arguments: arguments.clone(),
                self_type: self_type.clone(),
                associated: BTreeMap::new(),
            },
            span,
        });
        self.pending_trait_methods.push(PendingMethod {
            trait_name,
            method: method.clone(),
            self_type,
            arguments,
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
            let arguments = usage
                .arguments
                .iter()
                .map(|ty| self.resolve(ty))
                .collect::<Vec<_>>();
            for argument in &arguments {
                argument.free_variables(&mut variables);
            }
            let named_monad =
                usage.trait_name == "Core.Monad.Monad" && matches!(self_type, Type::Named { .. });
            if !variables.is_empty() && !named_monad {
                self.generic_trait_methods.insert(
                    usage.span,
                    GenericTraitMethod {
                        trait_name: usage.trait_name.clone(),
                        arguments,
                        method: usage.method.clone(),
                        self_type,
                    },
                );
                self.deferred_trait_methods.push(usage);
                continue;
            }
            let Type::Named {
                name,
                arguments: target_arguments,
            } = self_type
            else {
                return Err(self.error(
                    usage.span,
                    "trait method dispatch requires a named Self type",
                ));
            };
            let instance = self
                .trait_instances
                .get(&(usage.trait_name.clone(), name.clone(), arguments.clone()))
                .filter(|_| supported_trait_target(&usage.trait_name, &target_arguments))
                .ok_or_else(|| {
                    self.error(
                        usage.span,
                        format!("no implementation of `{}` for `{name}`", usage.trait_name),
                    )
                })?;
            if instance.foreign {
                self.generic_trait_methods.insert(
                    usage.span,
                    GenericTraitMethod {
                        trait_name: usage.trait_name,
                        arguments,
                        self_type: Type::named(&name),
                        method: usage.method,
                    },
                );
                continue;
            }
            let expected = instance
                .expand_for_target(
                    &usage.template,
                    &self.traits[&usage.trait_name],
                    &target_arguments,
                )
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
