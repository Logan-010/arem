use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DefinedType {
    pub public: bool,
    pub parameters: Vec<u32>,
    pub lifetime_count: usize,
    pub outlives: Vec<(usize, usize)>,
    pub constructors: Vec<DefinedConstructor>,
    pub fields: Option<Vec<DefinedField>>,
    pub opaque: bool,
    pub rust: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DefinedField {
    pub public: bool,
    pub name: String,
    pub ty: Type,
    pub callable_lifetime: Option<Type>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DefinedConstructor {
    pub name: String,
    pub payload: Option<Type>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TraitDefinition {
    pub public: bool,
    pub self_name: String,
    pub parameters: Vec<u32>,
    pub rust: Option<String>,
    pub rust_methods: BTreeMap<String, RustMethod>,
    pub associated: BTreeMap<String, String>,
    pub methods: BTreeMap<String, Type>,
}

impl TraitDefinition {
    /// A foreign bound with no operators or projections is proved by rustc.
    pub(crate) fn rust_checked_bound(&self) -> bool {
        self.rust.is_some()
            && self.methods.is_empty()
            && self.associated.is_empty()
            && self.parameters.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RustMethod {
    pub name: String,
    pub borrowed: Vec<bool>,
    pub nullary: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SourceLocation {
    pub module: PathBuf,
    pub span: Span,
}

pub type MethodRef = SourceLocation;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonadInstance {
    pub trait_name: String,
    pub target: String,
    pub payload_index: usize,
    pub bind: MethodRef,
    pub bind_type: Type,
    pub variables: BTreeSet<u32>,
}

impl Inferencer {
    pub(super) fn qualified(&self, name: &str) -> String {
        format!(
            "{}.{}",
            if self.module_name.is_empty() {
                "Standalone"
            } else {
                &self.module_name
            },
            name
        )
    }

    pub(super) fn declare_type(
        &mut self,
        declaration: &syntax::TypeDeclaration,
        environment: &mut Environment,
        exports: &mut Environment,
        type_exports: &mut BTreeMap<String, String>,
    ) -> Result<(), Diagnostic> {
        let name = self.qualified(&declaration.name);
        if self.types.contains_key(&name) {
            return Err(self.error(declaration.span, "duplicate type declaration"));
        }
        let mut variables = AnnotationVariables::new();
        let mut parameters = Vec::new();
        for parameter in declaration
            .lifetimes
            .iter()
            .map(|name| lifetime_key(name))
            .chain(declaration.parameters.iter().cloned())
        {
            let ty = self.fresh();
            let Type::Variable(id) = ty else {
                unreachable!()
            };
            parameters.push(id);
            variables.insert(parameter, ty);
        }
        if let Some(rust) = &declaration.rust {
            validate_rust_path(rust).map_err(|message| self.error(declaration.span, message))?;
        }
        for attribute in declaration.all_rust_attributes() {
            if matches!(
                name.as_str(),
                crate::stdlib::IO_TYPE | crate::stdlib::RESULT_TYPE
            ) {
                return Err(self.error(
                    attribute.span,
                    "this type has a compiler-provided Rust representation",
                ));
            }
            for path in attribute.paths() {
                validate_rust_path(path).map_err(|message| self.error(attribute.span, message))?;
            }
        }
        self.type_scope
            .insert(declaration.name.clone(), name.clone());
        self.type_definitions
            .insert(name.clone(), self.location(declaration.name_span));
        self.types.insert(
            name.clone(),
            DefinedType {
                public: declaration.public,
                parameters: parameters.clone(),
                lifetime_count: declaration.lifetimes.len(),
                outlives: declaration.outlives.clone(),
                constructors: Vec::new(),
                fields: None,
                opaque: declaration.opaque,
                rust: declaration.rust.clone(),
            },
        );
        if let Some(fields) = &declaration.fields {
            let mut defined = Vec::new();
            let mut names = BTreeSet::new();
            for field in fields {
                if !names.insert(&field.name) {
                    return Err(self.error(field.span, "duplicate record field declaration"));
                }
                let ty = self.annotation(&field.ty, &mut variables)?;
                let callable_lifetime = if let Some(lifetime) = &field.callable_lifetime {
                    if ty.callable_parts().is_none() {
                        return Err(self.error(
                            field.span,
                            "an environment lifetime requires a callable record field",
                        ));
                    }
                    Some(self.annotation_lifetime(lifetime, &variables, field.span)?)
                } else {
                    None
                };
                if variables.len() != parameters.len() {
                    return Err(
                        self.error(field.span, "undeclared type variable in record definition")
                    );
                }
                validate_regular_recursion(&ty, &name, &parameters)
                    .map_err(|message| self.error(field.span, message))?;
                if self.is_core_module() && contains_named(&ty, &name) {
                    return Err(self.error(
                        field.span,
                        "recursive data layouts require allocation; define them outside Core",
                    ));
                }
                defined.push(DefinedField {
                    public: field.public,
                    name: field.name.clone(),
                    ty,
                    callable_lifetime,
                });
            }
            self.types.get_mut(&name).unwrap().fields = Some(defined);
        }
        let mut constructors = Vec::new();
        let mut names = BTreeSet::new();
        for constructor in &declaration.constructors {
            if !names.insert(constructor.name.clone())
                || self.types.iter().any(|(nominal, definition)| {
                    nominal
                        .rsplit_once('.')
                        .is_some_and(|(module, _)| module == self.module_name)
                        && definition
                            .constructors
                            .iter()
                            .any(|defined| defined.name == constructor.name)
                })
            {
                return Err(self.error(constructor.span, "duplicate constructor declaration"));
            }
            let payload = constructor
                .payload
                .as_ref()
                .map(|ty| self.annotation(ty, &mut variables))
                .transpose()?;
            if variables.len() != parameters.len() {
                return Err(self.error(
                    constructor.span,
                    "undeclared type variable in type definition",
                ));
            }
            if let Some(payload) = &payload {
                validate_regular_recursion(payload, &name, &parameters)
                    .map_err(|message| self.error(constructor.span, message))?;
                if self.is_core_module() && contains_named(payload, &name) {
                    return Err(self.error(
                        constructor.span,
                        "recursive data layouts require allocation; define them outside Core",
                    ));
                }
            }
            constructors.push(DefinedConstructor {
                name: constructor.name.clone(),
                payload,
            });
        }
        self.types.get_mut(&name).unwrap().constructors = constructors.clone();
        self.type_names.insert(declaration.span, name.clone());
        if declaration.public {
            type_exports.insert(declaration.name.clone(), name.clone());
        }
        let result = Type::Named {
            name: name.clone(),
            arguments: parameters
                .iter()
                .enumerate()
                .map(|(index, id)| {
                    let argument = Type::Variable(*id);
                    if index < declaration.lifetimes.len() {
                        lifetime_type(argument)
                    } else {
                        argument
                    }
                })
                .collect(),
        };
        for (constructor, syntax) in constructors.into_iter().zip(&declaration.constructors) {
            let ty = constructor.payload.map_or_else(
                || result.clone(),
                |payload| Type::function(payload, result.clone()),
            );
            let scheme = Scheme {
                variables: parameters.iter().copied().collect(),
                ty,
                constructor: Some(name.clone()),
                predicates: Vec::new(),
                definition: Some(self.location(Span {
                    start: syntax.span.start,
                    end: syntax.span.start + syntax.name.len(),
                })),
            };
            environment.insert(constructor.name.clone(), scheme.clone());
            if declaration.public && !declaration.opaque {
                exports.insert(constructor.name, scheme);
            } else {
                exports.remove(&constructor.name);
            }
        }
        Ok(())
    }

    pub(super) fn declare_foreign(
        &mut self,
        declaration: &syntax::ForeignDeclaration,
    ) -> Result<(Type, Vec<Predicate>), Diagnostic> {
        validate_rust_path(&declaration.rust)
            .map_err(|message| self.error(declaration.span, message))?;
        if declaration.pure && !declaration.type_parameters.is_empty() {
            return Err(self.error(
                declaration.span,
                "pure foreign declarations cannot have generic parameters",
            ));
        }
        let mut variables = AnnotationVariables::new();
        let mut declared = BTreeSet::new();
        for parameter in &declaration.type_parameters {
            if !parameter.outlives.is_empty() {
                return Err(self.error(
                    parameter.span,
                    "foreign generic parameters cannot have outlives bounds",
                ));
            }
            let name = if parameter.lifetime {
                lifetime_key(&parameter.name)
            } else {
                parameter.name.clone()
            };
            variables.insert(name.clone(), self.fresh());
            declared.insert(name);
        }
        let ty = self.annotation(&declaration.signature, &mut variables)?;
        let mut predicates = Vec::new();
        for parameter in &declaration.type_parameters {
            for bound in &parameter.bounds {
                let spelling = bound.path.join(".");
                let trait_name = self.trait_scope.get(&spelling).ok_or_else(|| {
                    self.error(bound.span, format!("unknown trait bound `{spelling}`"))
                })?;
                if !self.traits[trait_name].rust_checked_bound()
                    || !bound.arguments.is_empty()
                    || !bound.associated.is_empty()
                {
                    return Err(self.error(
                        bound.span,
                        "foreign generic trait bounds require a Rust trait bridge with no type parameters, methods, or associated types",
                    ));
                }
                let predicate = Predicate {
                    trait_name: trait_name.clone(),
                    arguments: Vec::new(),
                    self_type: variables[&parameter.name].clone(),
                    associated: BTreeMap::new(),
                };
                if predicates.contains(&predicate) {
                    return Err(self.error(bound.span, "duplicate resolved trait bound"));
                }
                predicates.push(predicate);
            }
        }
        if !declared.is_empty() {
            let mut used = BTreeSet::new();
            ty.free_variables(&mut used);
            for parameter in &declaration.type_parameters {
                let name = if parameter.lifetime {
                    lifetime_key(&parameter.name)
                } else {
                    parameter.name.clone()
                };
                if let Some(var) = variables.get(&name)
                    && let Type::Variable(id) = var
                    && !used.contains(id)
                {
                    return Err(self.error(
                        parameter.span,
                        format!(
                            "generic parameter `'{}`` is not used in the foreign signature",
                            parameter.name
                        ),
                    ));
                }
            }
            for (name, var) in &variables {
                if !declared.contains(name)
                    && let Type::Variable(id) = var
                    && used.contains(id)
                {
                    let display = name.strip_prefix("@lifetime:").unwrap_or(name);
                    return Err(self.error(
                        declaration.signature.span,
                        format!(
                            "`{display}` in the foreign signature must be declared in the generic parameter list"
                        ),
                    ));
                }
            }
        }
        if declaration.asynchronous {
            if ty.callable_parts().is_none() {
                return Err(self.error(
                    declaration.span,
                    "foreign async calls require at least one argument",
                ));
            }
            fn async_result(ty: Type) -> Type {
                match ty {
                    Type::Function(argument, output) => {
                        Type::Function(argument, Box::new(async_result(*output)))
                    }
                    Type::Named {
                        name,
                        mut arguments,
                    } if name == "FnOnce" => {
                        let output = arguments.pop().expect("checked callable result");
                        arguments.push(async_result(output));
                        Type::Named { name, arguments }
                    }
                    output => Type::Named {
                        name: crate::stdlib::FOREIGN_ASYNC_TYPE.into(),
                        arguments: vec![output],
                    },
                }
            }
            return Ok((async_result(ty), predicates));
        }
        if declaration.pure {
            if crate::infer::pure_signature(&ty, &self.types, false, "").is_none() {
                return Err(self.error(declaration.signature.span, "pure foreign functions require one concrete argument and result with native Rust types and without IO; use Unit for nullary calls"));
            }
            return Ok((ty, predicates));
        }
        let mut result = &ty;
        while let Some((_, following, _)) = result.callable_parts() {
            result = following;
        }
        if !matches!(result, Type::Named { name, arguments } if name == "Core.IO.IO" && arguments.len() == 1)
        {
            return Err(self.error(
                declaration.signature.span,
                "foreign calls must return the ordinary Core.IO.IO action type",
            ));
        }
        if ty.callable_parts().is_none() {
            return Err(self.error(declaration.span, "foreign declarations currently require at least one argument (use Unit for nullary Rust calls)"));
        }
        Ok((ty, predicates))
    }

    pub(super) fn declare_family_implementation(
        &mut self,
        implementation: &syntax::Implementation,
        environment: &Environment,
    ) -> Result<(), Diagnostic> {
        let spelling = implementation.trait_path.join(".");
        let trait_name = self.trait_scope.get(&spelling).cloned().ok_or_else(|| {
            self.error(implementation.span, format!("unknown trait `{spelling}`"))
        })?;
        let definition = self.traits[&trait_name].clone();
        let Some(action_binding) = implementation.associated.first().filter(|binding| {
            implementation.associated.len() == 1
                && definition.associated.contains_key(&binding.name)
        }) else {
            return Err(self.error(
                implementation.span,
                "implementation associated type does not match its trait",
            ));
        };
        let associated = &definition.associated[&action_binding.name];
        if action_binding.parameters.len() != 1 {
            return Err(self.error(
                action_binding.span,
                "associated Action requires one type parameter",
            ));
        }
        let mut header_variables = AnnotationVariables::new();
        for name in &implementation.parameters {
            header_variables.insert(name.clone(), self.fresh());
        }
        let target_type = self.annotation(&implementation.target, &mut header_variables)?;
        if header_variables.len() != implementation.parameters.len() {
            return Err(self.error(
                implementation.target.span,
                "undeclared type variable in implementation target",
            ));
        }
        let Type::Named {
            name: target,
            arguments: target_arguments,
        } = &target_type
        else {
            return Err(self.error(
                implementation.target.span,
                "implementation target must be a named type",
            ));
        };
        let implementation_key = (trait_name.clone(), target.clone(), Vec::new());
        if self.implemented_traits.contains(&implementation_key) {
            return Err(self.error(
                implementation.span,
                "overlapping implementation for this trait and type",
            ));
        }
        let declared_arguments: Vec<_> = implementation
            .parameters
            .iter()
            .map(|name| header_variables[name].clone())
            .collect();
        if target_arguments != &declared_arguments {
            return Err(self.error(implementation.target.span, "implementation target must forward its declared type parameters unchanged; specialized implementations are not supported"));
        }
        let parameter = self.fresh();
        let monad = trait_name == "Core.Monad.Monad";
        let mut variables = if monad {
            header_variables
        } else {
            AnnotationVariables::new()
        };
        variables.insert(action_binding.parameters[0].clone(), parameter.clone());
        let action = self.annotation(&action_binding.value, &mut variables)?;
        let Type::Named {
            name: constructor,
            arguments,
        } = &action
        else {
            return Err(self.error(
                action_binding.value.span,
                "associated action must be a named type",
            ));
        };
        if monad && target != constructor {
            return Err(self.error(
                implementation.span,
                "Monad must be implemented directly for its Action type, not a separate marker",
            ));
        }
        let payload_index = if monad {
            let index = arguments.iter().position(|ty| *ty == parameter);
            if arguments.len() != target_arguments.len()
                || !index.is_some_and(|index| {
                    arguments
                        .iter()
                        .enumerate()
                        .all(|(slot, ty)| slot == index || *ty == target_arguments[slot])
                })
            {
                return Err(self.error(
                    action_binding.value.span,
                    "associated Action must replace one target parameter and forward the others unchanged",
                ));
            }
            index.expect("checked payload position")
        } else {
            if arguments != std::slice::from_ref(&parameter) {
                return Err(self.error(
                    action_binding.value.span,
                    "associated Action must forward its single type parameter unchanged",
                ));
            }
            0
        };
        let Type::Variable(parameter) = parameter else {
            unreachable!("fresh associated type parameter");
        };
        let alias = traits::TypeAlias {
            parameters: vec![parameter],
            value: action,
        };
        let aliases = BTreeMap::from([(associated.clone(), alias.clone())]);
        if self
            .instances
            .iter()
            .any(|instance| instance.trait_name == trait_name && &instance.target == target)
        {
            return Err(self.error(
                implementation.span,
                "overlapping implementation for this trait and type",
            ));
        }
        let mut methods = BTreeMap::new();
        let mut bind_scheme = None;
        for method in &implementation.methods {
            if method.parameters.is_empty() && !is_function(&method.value) {
                return Err(self.error(method.span, "implementation methods currently require function parameters or a function literal"));
            }
            let expected = definition
                .methods
                .get(&method.name)
                .ok_or_else(|| self.error(method.span, "method is not declared by the trait"))?;
            if methods.contains_key(&method.name) {
                return Err(self.error(method.span, "duplicate implementation method"));
            }
            let actual = self.binding(environment, method)?;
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
            if method.name == "bind" {
                bind_scheme = Some(self.generalize(environment, &actual));
            }
            let expected = traits::expand_aliases(expected, &aliases)
                .map_err(|message| self.error(method.span, message))?;
            // Check universality with rigid skolems, without contaminating the
            // inferred body types used by native specialization.
            let mut free = BTreeSet::new();
            expected.free_variables(&mut free);
            let replacements = free
                .into_iter()
                .map(|id| {
                    (
                        id,
                        Type::named(&format!("@rigid_{}_{}", method.span.start, id)),
                    )
                })
                .collect();
            let saved = self.substitutions.clone();
            let validation = self.unify(&actual, &expected.replace(&replacements), method.span);
            let captures_are_valid = environment.values().all(|scheme| {
                let mut free = BTreeSet::new();
                scheme.ty.free_variables(&mut free);
                free.difference(&scheme.variables)
                    .all(|id| !has_rigid(&self.resolve(&Type::Variable(*id))))
            });
            self.substitutions = saved;
            validation?;
            if !captures_are_valid {
                return Err(self.error(
                    method.span,
                    "generic implementation cannot constrain captured monomorphic values",
                ));
            }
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
        self.implemented_traits.insert(implementation_key.clone());
        if monad {
            let bind = methods
                .get("bind")
                .ok_or_else(|| self.error(implementation.span, "Monad must declare bind"))?
                .clone();
            let scheme = bind_scheme.expect("checked bind implementation");
            self.instances.push(MonadInstance {
                trait_name: trait_name.clone(),
                target: target.clone(),
                payload_index,
                bind,
                bind_type: scheme.ty,
                variables: scheme.variables,
            });
        }
        self.trait_instances.insert(
            implementation_key,
            traits::TraitInstance {
                aliases: BTreeMap::from([
                    (
                        definition.self_name,
                        traits::TypeAlias {
                            parameters: vec![],
                            value: target_type,
                        },
                    ),
                    (associated.clone(), alias),
                ]),
                methods,
                foreign: false,
                module: self.module_path.clone(),
                span: implementation.span,
            },
        );
        Ok(())
    }

    pub(super) fn select_monad(
        &self,
        action: &Type,
        result: &Type,
        span: Span,
    ) -> Result<MonadInstance, Diagnostic> {
        let action = self.resolve(action);
        let result = self.resolve(result);
        let known = match (&action, &result) {
            (Type::Named { name, .. }, _) => Some(name),
            (_, Type::Named { name, .. }) => Some(name),
            _ => None,
        };
        let candidates = self
            .instances
            .iter()
            .filter(|instance| known.is_none_or(|name| name == &instance.target))
            .filter(|instance| {
                self.types[&instance.target].public
                    || self
                        .type_scope
                        .values()
                        .any(|name| name == &instance.target)
            })
            .filter(|instance| {
                self.traits[&instance.trait_name].public
                    || self
                        .trait_scope
                        .values()
                        .any(|name| name == &instance.trait_name)
            })
            .collect::<Vec<_>>();
        if candidates.len() != 1 {
            return Err(self.error(
                span,
                "let* requires one unambiguous Core.Monad.Monad implementation for its action type",
            ));
        }
        Ok(candidates[0].clone())
    }

    pub(super) fn ensure_public_type(&self, ty: &Type, span: Span) -> Result<(), Diagnostic> {
        match ty {
            Type::Named { name, arguments } => {
                if let Some((trait_name, _)) = traits::projection_parts(name)
                    && !self.traits[trait_name].public
                {
                    return Err(self.error(
                        span,
                        format!("public interface exposes private trait `{trait_name}`"),
                    ));
                }
                if self
                    .types
                    .get(name)
                    .is_some_and(|definition| !definition.public)
                {
                    return Err(self.error(span, format!("public interface exposes private type `{name}`; declare the type pub or keep the interface private")));
                }
                for argument in arguments {
                    self.ensure_public_type(argument, span)?;
                }
            }
            Type::Function(argument, result) => {
                self.ensure_public_type(argument, span)?;
                self.ensure_public_type(result, span)?;
            }
            Type::Variable(_) => {}
        }
        Ok(())
    }
}

pub(super) fn contains_named(ty: &Type, target: &str) -> bool {
    match ty {
        Type::Named { name, arguments } => {
            name == target || arguments.iter().any(|ty| contains_named(ty, target))
        }
        Type::Function(a, b) => contains_named(a, target) || contains_named(b, target),
        _ => false,
    }
}

fn validate_regular_recursion(
    ty: &Type,
    target: &str,
    parameters: &[u32],
) -> Result<(), &'static str> {
    match ty {
        Type::Named { name, arguments } => {
            if name == target
                && (arguments.len() != parameters.len()
                    || arguments
                        .iter()
                        .zip(parameters)
                        .any(|(argument, id)| lifetime_parameter(argument) != &Type::Variable(*id)))
            {
                return Err(
                    "type-changing recursive arguments are not supported; recursive uses must preserve the declared type parameters",
                );
            }
            for argument in arguments {
                validate_regular_recursion(argument, target, parameters)?;
            }
        }
        Type::Function(a, b) => {
            validate_regular_recursion(a, target, parameters)?;
            validate_regular_recursion(b, target, parameters)?;
        }
        _ => (),
    }
    Ok(())
}

pub(super) fn has_rigid(ty: &Type) -> bool {
    match ty {
        Type::Named { name, arguments } => {
            name.starts_with("@rigid_") || arguments.iter().any(has_rigid)
        }
        Type::Function(a, b) => has_rigid(a) || has_rigid(b),
        _ => false,
    }
}

pub(super) fn validate_rust_path(path: &str) -> Result<(), &'static str> {
    if path.is_empty()
        || path.split("::").any(|part| {
            part.is_empty()
                || !part.chars().enumerate().all(|(i, ch)| {
                    ch == '_' || ch.is_ascii_alphabetic() || (i > 0 && ch.is_ascii_digit())
                })
        })
    {
        Err(
            "Rust paths must contain only ::-separated identifiers; expressions, macros, and generic arguments are not supported here",
        )
    } else {
        Ok(())
    }
}
