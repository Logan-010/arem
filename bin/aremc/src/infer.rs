//! Let-polymorphic inference with source imports, nominal wrappers, explicit
//! foreign signatures, and source-defined associated action families.
//!
//! Ordinary trait predicates and qualified associated projections are inferred.
//! Pure Rust trait bridges and contextual callable signatures are checked.
//! A projected action can identify a Monad family for `let*`.
//! In particular, an unknown name never acquires a guessed type.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::PathBuf;

use crate::diagnostic::Diagnostic;
use crate::lexer::Span;
use crate::project::{Project, ProjectError};
use crate::syntax::{self, Binding, Expr, ExprKind, Item, Module, TypeKind};

mod constraints;
mod declarations;
mod imports;
mod numbers;
mod operators;
mod patterns;
mod records;
mod traits;
pub use declarations::{
    DefinedField, DefinedType, MethodRef, MonadInstance, RustMethod, TraitDefinition,
};
pub use patterns::CheckedPattern;
pub use traits::{TraitInstance, TypeAlias, normalize_type};
pub(crate) use traits::{
    expand_aliases as expand_trait_aliases, monad_action_parts, supported_trait_target,
};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Type {
    Variable(u32),
    Named { name: String, arguments: Vec<Type> },
    Function(Box<Type>, Box<Type>),
}

impl Type {
    pub(crate) fn once(argument: Type, result: Type) -> Self {
        Self::Named {
            name: "FnOnce".into(),
            arguments: vec![argument, result],
        }
    }

    pub(crate) fn callable_parts(&self) -> Option<(&Type, &Type, bool)> {
        match self {
            Self::Function(a, b) => Some((a, b, false)),
            Self::Named { name, arguments } if name == "FnOnce" && arguments.len() == 2 => {
                Some((&arguments[0], &arguments[1], true))
            }
            _ => None,
        }
    }
    fn named(name: &str) -> Self {
        Self::Named {
            name: name.into(),
            arguments: Vec::new(),
        }
    }

    fn function(argument: Type, result: Type) -> Self {
        Self::Function(Box::new(argument), Box::new(result))
    }

    fn free_variables(&self, variables: &mut BTreeSet<u32>) {
        match self {
            Self::Variable(id) => {
                variables.insert(*id);
            }
            Self::Named { arguments, .. } => {
                for argument in arguments {
                    argument.free_variables(variables);
                }
            }
            Self::Function(argument, result) => {
                argument.free_variables(variables);
                result.free_variables(variables);
            }
        }
    }

    pub(crate) fn replace(&self, replacements: &BTreeMap<u32, Type>) -> Type {
        match self {
            Self::Variable(id) => replacements
                .get(id)
                .cloned()
                .unwrap_or_else(|| self.clone()),
            Self::Named { name, arguments } => Self::Named {
                name: name.clone(),
                arguments: arguments
                    .iter()
                    .map(|ty| ty.replace(replacements))
                    .collect(),
            },
            Self::Function(argument, result) => {
                Self::function(argument.replace(replacements), result.replace(replacements))
            }
        }
    }

    fn format(
        &self,
        f: &mut fmt::Formatter<'_>,
        names: &mut BTreeMap<u32, usize>,
        parenthesize: bool,
    ) -> fmt::Result {
        match self {
            Self::Variable(id) => {
                let next = names.len();
                let index = *names.entry(*id).or_insert(next);
                let letter = (b'a' + (index % 26) as u8) as char;
                if index < 26 {
                    write!(f, "'{letter}")
                } else {
                    write!(f, "'{letter}{}", index / 26)
                }
            }
            Self::Named { name, arguments } => {
                if name == "@tuple" {
                    if parenthesize {
                        write!(f, "(")?;
                    }
                    for (index, element) in arguments.iter().enumerate() {
                        if index > 0 {
                            write!(f, " * ")?;
                        }
                        element.format(f, names, true)?;
                    }
                    if parenthesize {
                        write!(f, ")")?;
                    }
                    return Ok(());
                }
                if name == "@ref" {
                    write!(f, "&")?;
                    if let Some(lifetime) = arguments.get(1) {
                        lifetime.format(f, names, false)?;
                        write!(f, " ")?;
                    }
                    return arguments[0].format(f, names, true);
                }
                if name == "@lifetime" {
                    return arguments[0].format(f, names, false);
                }
                if let Some((trait_name, associated)) = traits::projection_parts(name) {
                    write!(f, "{trait_name}.{associated}")?;
                } else {
                    write!(f, "{}", if name == "Core.IO.IO" { "IO" } else { name })?;
                }
                if !arguments.is_empty() {
                    write!(f, "<")?;
                    for (index, argument) in arguments.iter().enumerate() {
                        if index > 0 {
                            write!(f, ", ")?;
                        }
                        argument.format(f, names, false)?;
                    }
                    write!(f, ">")?;
                }
                Ok(())
            }
            Self::Function(argument, result) => {
                if parenthesize {
                    write!(f, "(")?;
                }
                argument.format(f, names, true)?;
                write!(f, " -> ")?;
                result.format(f, names, false)?;
                if parenthesize {
                    write!(f, ")")?;
                }
                Ok(())
            }
        }
    }
}

impl fmt::Display for Type {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.format(f, &mut BTreeMap::new(), false)
    }
}

/// Recursive layout edges are boxed by both native backends.
pub(crate) fn recursive_edge(ty: &Type, nominal: &str) -> bool {
    declarations::contains_named(ty, nominal)
}

pub(crate) fn pure_scalar_signature(ty: &Type) -> Option<(&'static str, &'static str)> {
    fn scalar(ty: &Type) -> Option<&'static str> {
        let Type::Named { name, arguments } = ty else {
            return None;
        };
        if !arguments.is_empty() || name == "String" {
            return None;
        }
        crate::stdlib::builtin_type(name)?.native_rust
    }
    let Type::Function(argument, result) = ty else {
        return None;
    };
    Some((scalar(argument)?, scalar(result)?))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckedBinding {
    pub public: bool,
    pub name: String,
    pub ty: Type,
    pub predicates: Vec<Predicate>,
    pub outlives: Vec<(Type, Type)>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Predicate {
    pub trait_name: String,
    pub arguments: Vec<Type>,
    pub self_type: Type,
    pub associated: BTreeMap<String, Type>,
}

impl Predicate {
    pub(crate) fn types(&self) -> impl Iterator<Item = &Type> {
        std::iter::once(&self.self_type)
            .chain(&self.arguments)
            .chain(self.associated.values())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GenericTraitMethod {
    pub trait_name: String,
    pub arguments: Vec<Type>,
    pub method: String,
    pub self_type: Type,
}

impl fmt::Display for CheckedBinding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut names = BTreeMap::new();
        write!(f, "{} : ", self.name)?;
        self.ty.format(f, &mut names, false)?;
        for (index, predicate) in self.predicates.iter().enumerate() {
            write!(f, "{}", if index == 0 { " where " } else { ", " })?;
            predicate.self_type.format(f, &mut names, false)?;
            write!(f, ": {}", predicate.trait_name)?;
            if !predicate.arguments.is_empty() || !predicate.associated.is_empty() {
                write!(f, "<")?;
                for (index, argument) in predicate.arguments.iter().enumerate() {
                    if index > 0 {
                        write!(f, ", ")?;
                    }
                    argument.format(f, &mut names, false)?;
                }
                for (index, (name, ty)) in predicate.associated.iter().enumerate() {
                    if index > 0 || !predicate.arguments.is_empty() {
                        write!(f, ", ")?;
                    }
                    write!(f, "{name} = ")?;
                    ty.format(f, &mut names, false)?;
                }
                write!(f, ">")?;
            }
        }
        for (index, (longer, shorter)) in self.outlives.iter().enumerate() {
            write!(
                f,
                "{}",
                if index == 0 && self.predicates.is_empty() {
                    " where "
                } else {
                    ", "
                }
            )?;
            longer.format(f, &mut names, false)?;
            write!(f, ": ")?;
            shorter.format(f, &mut names, false)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckedModule {
    /// Unqualified value names added/removed by each import directive.
    pub import_values: BTreeMap<Span, BTreeSet<String>>,
    pub bindings: Vec<CheckedBinding>,
    /// Resolved expression and binding types, keyed by source byte spans.
    pub expression_types: BTreeMap<Span, Type>,
    pub binding_types: BTreeMap<Span, Type>,
    pub checked_patterns: BTreeMap<Span, CheckedPattern>,
    pub types: BTreeMap<String, DefinedType>,
    pub type_exports: BTreeMap<String, String>,
    pub type_names: BTreeMap<Span, String>,
    pub trait_exports: BTreeMap<String, String>,
    pub bind_methods: BTreeMap<Span, BindTarget>,
    pub trait_methods: BTreeMap<Span, MethodRef>,
    pub generic_trait_methods: BTreeMap<Span, GenericTraitMethod>,
    pub traits: BTreeMap<String, TraitDefinition>,
    pub trait_instances: BTreeMap<(String, String, Vec<Type>), TraitInstance>,
    /// Call-site Self substitutions that are erased when Action is normalized.
    pub(crate) monad_call_arguments: BTreeMap<Span, BTreeMap<u32, Type>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BindTarget {
    Concrete(MethodRef),
    Generic,
}

#[derive(Clone)]
struct Scheme {
    variables: BTreeSet<u32>,
    ty: Type,
    constructor: Option<String>,
    predicates: Vec<Predicate>,
}

impl Scheme {
    fn monomorphic(ty: Type) -> Self {
        Self {
            variables: BTreeSet::new(),
            ty,
            constructor: None,
            predicates: Vec::new(),
        }
    }
}

type Environment = BTreeMap<String, Scheme>;
type AnnotationVariables = BTreeMap<String, Type>;

fn lifetime_key(name: &str) -> String {
    format!("@lifetime:{name}")
}

fn lifetime_type(parameter: Type) -> Type {
    Type::Named {
        name: "@lifetime".into(),
        arguments: vec![parameter],
    }
}

fn lifetime_parameter(ty: &Type) -> &Type {
    match ty {
        Type::Named { name, arguments } if name == "@lifetime" => &arguments[0],
        _ => ty,
    }
}
type Imports = BTreeMap<Vec<String>, Environment>;

pub fn check(module: &Module) -> Result<CheckedModule, Diagnostic> {
    crate::project::check_module(module.clone())
}

pub(crate) fn check_project(
    project: &Project,
) -> Result<BTreeMap<PathBuf, CheckedModule>, ProjectError> {
    // A shared allocator prevents type-variable ID collisions between files.
    let mut inferencer = Inferencer::default();
    let mut exports: BTreeMap<PathBuf, Environment> = BTreeMap::new();
    let mut checked: BTreeMap<PathBuf, CheckedModule> = BTreeMap::new();
    for path in &project.order {
        let module = &project.modules[path];
        inferencer.module_path = path.clone();
        let relative = path.strip_prefix(&project.source_root).unwrap_or(path);
        inferencer.module_name = relative
            .with_extension("")
            .to_string_lossy()
            .replace('/', ".");
        let imports = module
            .dependencies
            .iter()
            .map(|(name, dependency)| (name.clone(), exports[dependency].clone()))
            .collect();
        let type_imports = module
            .dependencies
            .iter()
            .map(|(name, dependency)| (name.clone(), checked[dependency].type_exports.clone()))
            .collect();
        let trait_imports = module
            .dependencies
            .iter()
            .map(|(name, dependency)| (name.clone(), checked[dependency].trait_exports.clone()))
            .collect();
        let (result, module_exports) = inferencer
            .module(
                &module.syntax,
                &imports,
                &type_imports,
                &trait_imports,
                path == &project.entry,
            )
            .map_err(|diagnostic| module.error(diagnostic))?;
        exports.insert(path.clone(), module_exports);
        checked.insert(path.clone(), result);
    }
    Ok(checked)
}

#[derive(Default)]
struct Inferencer {
    next_variable: u32,
    substitutions: BTreeMap<u32, Type>,
    expression_types: BTreeMap<Span, Type>,
    binding_types: BTreeMap<Span, Type>,
    binding_outlives: BTreeMap<Span, Vec<(Type, Type)>>,
    checked_patterns: BTreeMap<Span, CheckedPattern>,
    numeric_constraints: BTreeMap<u32, u16>,
    numeric_literals: Vec<numbers::LiteralUse>,
    projected_numbers: Vec<(Type, u16, Span)>,
    pending_matches: Vec<patterns::PendingMatch>,
    module_path: PathBuf,
    module_name: String,
    types: BTreeMap<String, DefinedType>,
    type_scope: BTreeMap<String, String>,
    trait_scope: BTreeMap<String, String>,
    traits: BTreeMap<String, TraitDefinition>,
    instances: Vec<MonadInstance>,
    bind_methods: BTreeMap<Span, BindTarget>,
    type_names: BTreeMap<Span, String>,
    trait_instances: BTreeMap<(String, String, Vec<Type>), traits::TraitInstance>,
    monad_call_arguments: BTreeMap<Span, BTreeMap<u32, Type>>,
    implemented_traits: BTreeSet<(String, String, Vec<Type>)>,
    associated_aliases: BTreeMap<String, traits::TypeAlias>,
    pending_trait_methods: Vec<traits::PendingMethod>,
    deferred_trait_methods: Vec<traits::PendingMethod>,
    trait_methods: BTreeMap<Span, MethodRef>,
    generic_trait_methods: BTreeMap<Span, GenericTraitMethod>,
    obligations: Vec<traits::Obligation>,
    projection_equalities: Vec<(Type, Type, Span)>,
    binding_predicates: BTreeMap<Span, Vec<Predicate>>,
    explicit_type_scope: AnnotationVariables,
    given_predicates: Vec<Predicate>,
    inferred_monad_targets: Vec<Type>,
    binding_depth: usize,
}

impl Inferencer {
    fn fresh(&mut self) -> Type {
        let id = self.next_variable;
        self.next_variable += 1;
        Type::Variable(id)
    }

    fn resolve(&self, ty: &Type) -> Type {
        self.resolve_type(ty, false)
    }

    fn resolve_type(&self, ty: &Type, preserve_monad_action: bool) -> Type {
        self.resolve_with_bounds(ty, preserve_monad_action, true)
    }

    fn resolve_with_bounds(
        &self,
        ty: &Type,
        preserve_monad_action: bool,
        use_bounds: bool,
    ) -> Type {
        match ty {
            Type::Variable(id) => self.substitutions.get(id).map_or_else(
                || ty.clone(),
                |ty| self.resolve_with_bounds(ty, preserve_monad_action, use_bounds),
            ),
            Type::Named { name, arguments } => {
                let arguments: Vec<_> = arguments
                    .iter()
                    .map(|ty| self.resolve_with_bounds(ty, preserve_monad_action, use_bounds))
                    .collect();
                if use_bounds && let Some(assumed) = self.given_projection(name, &arguments) {
                    self.resolve_with_bounds(assumed, preserve_monad_action, false)
                } else if !(preserve_monad_action
                    && traits::projection_parts(name) == Some(("Core.Monad.Monad", "Action")))
                    && let Some(expanded) = self.expand_projection(name, &arguments)
                {
                    self.resolve_with_bounds(&expanded, preserve_monad_action, use_bounds)
                } else {
                    Type::Named {
                        name: name.clone(),
                        arguments,
                    }
                }
            }
            Type::Function(argument, result) => Type::function(
                self.resolve_with_bounds(argument, preserve_monad_action, use_bounds),
                self.resolve_with_bounds(result, preserve_monad_action, use_bounds),
            ),
        }
    }

    fn error(&self, span: Span, message: impl Into<String>) -> Diagnostic {
        Diagnostic {
            span,
            message: message.into(),
        }
    }

    fn is_core_module(&self) -> bool {
        crate::stdlib::by_path(&self.module_path).is_some_and(|module| module.name[0] == "Core")
    }

    fn unify(&mut self, left: &Type, right: &Type, span: Span) -> Result<(), Diagnostic> {
        self.primitive_output_context(&self.resolve(left), &self.resolve(right), span)?;
        self.primitive_output_context(&self.resolve(right), &self.resolve(left), span)?;
        // Keep the Self written in a Monad.Action annotation until call
        // evidence is selected; normalization erases it from the action type.
        let left = self.resolve_type(left, true);
        let right = self.resolve_type(right, true);
        if left == right {
            return Ok(());
        }
        match (&left, &right) {
            (Type::Variable(id), ty) | (ty, Type::Variable(id)) => {
                let mut variables = BTreeSet::new();
                ty.free_variables(&mut variables);
                if variables.contains(id) {
                    if traits::is_projection(ty) {
                        // A projection is not a structural constructor: T =
                        // <T as Trait>::Output is an equality obligation, not
                        // an infinite type (and not permission to assume it).
                        self.projection_equalities.push((left, right, span));
                        return Ok(());
                    }
                    return Err(self.error(
                        span,
                        format!("infinite type: a type variable occurs within {ty}"),
                    ));
                }
                self.numeric_binding(*id, &self.resolve(ty), span)?;
                self.substitutions.insert(*id, ty.clone());
                Ok(())
            }
            (Type::Function(a, b), Type::Function(c, d)) => {
                self.unify(a, c, span)?;
                self.unify(b, d, span)
            }
            _ if traits::is_projection(&left) || traits::is_projection(&right) => {
                self.projection_equalities.push((left, right, span));
                Ok(())
            }
            (
                Type::Named {
                    name: a,
                    arguments: args_a,
                },
                Type::Named {
                    name: b,
                    arguments: args_b,
                },
            ) if a == b && args_a.len() == args_b.len() => {
                for (a, b) in args_a.iter().zip(args_b) {
                    self.unify(a, b, span)?;
                }
                Ok(())
            }
            (
                Type::Named {
                    name: a,
                    arguments: args_a,
                },
                Type::Named {
                    name: b,
                    arguments: args_b,
                },
            ) if a == "@ref" && b == "@ref" => self.unify(&args_a[0], &args_b[0], span),
            _ => Err(self.error(
                span,
                format!("type mismatch: cannot unify {left} with {right}"),
            )),
        }
    }

    fn generalize(&self, environment: &Environment, ty: &Type) -> Scheme {
        let ty = self.resolve(ty);
        let mut variables = BTreeSet::new();
        ty.free_variables(&mut variables);
        for scheme in environment.values() {
            let mut free = BTreeSet::new();
            self.resolve(&scheme.ty).free_variables(&mut free);
            for predicate in &scheme.predicates {
                for ty in predicate.types() {
                    self.resolve(ty).free_variables(&mut free);
                }
            }
            for variable in free.difference(&scheme.variables) {
                variables.remove(variable);
            }
        }
        // Primitive literal constraints remain weak/monomorphic: generic literal
        // conversions are separate from ordinary operator trait predicates.
        // Later context in this module may still select a width before defaulting.
        variables.retain(|variable| !self.numeric_constraints.contains_key(variable));
        Scheme {
            variables,
            ty,
            constructor: None,
            predicates: Vec::new(),
        }
    }

    fn generalize_binding(&self, environment: &Environment, ty: &Type, span: Span) -> Scheme {
        let mut scheme = self.generalize(environment, ty);
        // A strict value has one storage type. Leave unresolved variables
        // shared across its uses instead of instantiating them at each use.
        if scheme.ty.callable_parts().is_none() {
            scheme.variables.clear();
        }
        scheme.predicates = self
            .binding_predicates
            .get(&span)
            .cloned()
            .unwrap_or_default();
        scheme
    }

    fn instantiate(&mut self, scheme: &Scheme) -> Type {
        self.instantiate_at(scheme, None)
    }

    fn instantiate_at(&mut self, scheme: &Scheme, span: Option<Span>) -> Type {
        let replacements: BTreeMap<_, _> = scheme
            .variables
            .iter()
            .map(|id| (*id, self.fresh()))
            .collect();
        for predicate in &scheme.predicates {
            let self_type = self.resolve(&predicate.self_type);
            if predicate.trait_name == "Core.Monad.Monad"
                && let (Some(span), Type::Variable(id)) = (span, &self_type)
                && let Some(argument) = replacements.get(id)
            {
                self.monad_call_arguments
                    .entry(span)
                    .or_default()
                    .insert(*id, argument.clone());
            }
            self.obligations.push(traits::Obligation {
                predicate: Predicate {
                    trait_name: predicate.trait_name.clone(),
                    arguments: predicate
                        .arguments
                        .iter()
                        .map(|ty| self.resolve(ty).replace(&replacements))
                        .collect(),
                    self_type: self_type.replace(&replacements),
                    associated: predicate
                        .associated
                        .iter()
                        .map(|(name, ty)| (name.clone(), self.resolve(ty).replace(&replacements)))
                        .collect(),
                },
                span: span.unwrap_or(Span { start: 0, end: 0 }),
            });
        }
        self.resolve(&scheme.ty).replace(&replacements)
    }

    fn module(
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
        let mut exports = Environment::new();
        let mut type_exports = BTreeMap::new();
        let mut trait_exports = BTreeMap::new();
        let mut bindings = Vec::new();
        let mut strict_values = Vec::new();
        let mut import_values = BTreeMap::new();
        let mut owners = BTreeMap::new();
        let mut opened = BTreeSet::new();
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
                Item::Let(binding) => {
                    let ty = self.binding(&environment, binding)?;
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
                    let scheme = self.generalize_binding(&environment, &ty, binding.span);
                    if scheme.ty.callable_parts().is_none() {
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
                Item::Foreign(declaration) => {
                    let ty = self.declare_foreign(declaration)?;
                    self.binding_types.insert(declaration.span, ty.clone());
                    let scheme = self.generalize(&environment, &ty);
                    bindings.push(CheckedBinding {
                        public: declaration.public,
                        name: declaration.name.clone(),
                        ty,
                        predicates: Vec::new(),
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
                checked_patterns,
                types: self.types.clone(),
                type_exports,
                type_names: std::mem::take(&mut self.type_names),
                trait_exports,
                bind_methods: std::mem::take(&mut self.bind_methods),
                trait_methods: std::mem::take(&mut self.trait_methods),
                generic_trait_methods: std::mem::take(&mut self.generic_trait_methods),
                traits: self.traits.clone(),
                trait_instances: self.trait_instances.clone(),
                monad_call_arguments,
            },
            exports,
        ))
    }

    fn binding(
        &mut self,
        environment: &Environment,
        binding: &Binding,
    ) -> Result<Type, Diagnostic> {
        self.binding_expected(environment, binding, None)
    }

    fn binding_expected(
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
            local.insert(binding.name.clone(), Scheme::monomorphic(ty.clone()));
            Some(ty)
        } else {
            None
        };
        let setup = self.begin_generic_binding(binding)?;
        let mut annotations = self.explicit_type_scope.clone();
        let pending_start = self.pending_trait_methods.len();
        let parameters = self.parameters(&mut local, &binding.parameters, &mut annotations)?;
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
        self.expression_expected(&local, &binding.value, &mut annotations, &result)?;
        self.finish_generic_binding(environment, binding, &ty, &annotations, &setup)?;
        self.finish_trait_methods(pending_start)?;
        let ty = self.resolve(&ty);
        self.end_generic_binding(setup);
        self.binding_types.insert(binding.span, ty.clone());
        Ok(ty)
    }

    fn parameters(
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
                environment.insert(parameter.name.clone(), Scheme::monomorphic(ty.clone()));
            }
            types.push(ty);
        }
        Ok(types)
    }

    fn annotation(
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

    fn annotation_lifetime(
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

    fn expression(
        &mut self,
        environment: &Environment,
        expression: &Expr,
        annotations: &mut AnnotationVariables,
    ) -> Result<Type, Diagnostic> {
        self.expression_in_context(environment, expression, annotations, None)
    }

    fn expression_expected(
        &mut self,
        environment: &Environment,
        expression: &Expr,
        annotations: &mut AnnotationVariables,
        expected: &Type,
    ) -> Result<Type, Diagnostic> {
        // Context guides inference, but never coerces reusable/consuming callables
        // or replaces the final equality check (including for leaf expressions).
        let ty =
            self.expression_in_context(environment, expression, annotations, Some(expected))?;
        self.unify(&ty, expected, expression.span)?;
        let ty = self.resolve(&ty);
        self.expression_types.insert(expression.span, ty.clone());
        Ok(ty)
    }

    fn expression_in_context(
        &mut self,
        environment: &Environment,
        expression: &Expr,
        annotations: &mut AnnotationVariables,
        expected: Option<&Type>,
    ) -> Result<Type, Diagnostic> {
        let span = expression.span;
        let ty = match &expression.kind {
            ExprKind::Tuple(elements) => {
                let arguments = elements.iter().map(|_| self.fresh()).collect::<Vec<_>>();
                let tuple = Type::Named {
                    name: "@tuple".into(),
                    arguments: arguments.clone(),
                };
                if let Some(expected) = expected {
                    self.unify(expected, &tuple, span)?;
                }
                for (element, ty) in elements.iter().zip(&arguments) {
                    self.expression_expected(environment, element, annotations, ty)?;
                }
                Ok(self.resolve(&tuple))
            }
            ExprKind::Number(literal) => self.numeric_literal(literal, span),
            ExprKind::String(_) if self.is_core_module() => {
                Err(self.error(span, "owned String literals are unavailable in Core"))
            }
            ExprKind::String(_) => Ok(Type::named("String")),
            ExprKind::Character(_) => Ok(Type::named("Char")),
            ExprKind::Boolean(_) => Ok(Type::named("Bool")),
            ExprKind::Unit => Ok(Type::named("Unit")),
            ExprKind::Record { base, fields } => self.record_expression(
                environment,
                base.as_deref(),
                fields,
                annotations,
                expected,
                span,
            ),
            ExprKind::Field { value, name } => {
                if let Some(path) = expression.value_path()
                    && (environment.contains_key(&path.join("."))
                        || path.split_last().is_some_and(|(_, prefix)| {
                            self.trait_scope.contains_key(&prefix.join("."))
                        }))
                {
                    return self.expression(
                        environment,
                        &Expr {
                            kind: ExprKind::Name(path),
                            span,
                        },
                        annotations,
                    );
                }
                let ty = self.expression(environment, value, annotations)?;
                self.record_field(&ty, name, span)
            }
            ExprKind::Name(path) => {
                let name = path.join(".");
                if let Some(scheme) = environment.get(&name) {
                    Ok(self.instantiate_at(scheme, Some(span)))
                } else {
                    self.trait_method(path, span)
                }
            }
            ExprKind::Apply { function, argument } => {
                let function_type = self.expression(environment, function, annotations)?;
                let argument_type = self.fresh();
                let result = expected.cloned().unwrap_or_else(|| self.fresh());
                let callable = if matches!(self.resolve(&function_type), Type::Named { name, .. } if name == "FnOnce")
                {
                    Type::once(argument_type.clone(), result.clone())
                } else {
                    Type::function(argument_type.clone(), result.clone())
                };
                self.unify(&function_type, &callable, span)?;
                self.expression_expected(environment, argument, annotations, &argument_type)?;
                Ok(self.resolve(&result))
            }
            ExprKind::Function {
                parameters,
                body,
                once,
            } => {
                let mut local = environment.clone();
                let parameters = self.parameters(&mut local, parameters, annotations)?;
                let result = self.fresh();
                let mut ty = result.clone();
                for parameter in parameters.into_iter().rev() {
                    ty = if *once {
                        Type::Named {
                            name: "FnOnce".into(),
                            arguments: vec![parameter, ty],
                        }
                    } else {
                        Type::function(parameter, ty)
                    };
                }
                if let Some(expected) = expected {
                    self.unify(&ty, expected, span)?;
                }
                self.expression_expected(&local, body, annotations, &result)?;
                Ok(ty)
            }
            ExprKind::Let { binding, body } => {
                let ty = self.binding(environment, binding)?;
                let scheme = self.generalize_binding(environment, &ty, binding.span);
                let mut local = environment.clone();
                local.insert(binding.name.clone(), scheme);
                self.expression_in_context(&local, body, annotations, expected)
            }
            ExprKind::LetBind {
                parameter,
                action,
                body,
            } => {
                let action_ty = self.expression(environment, action, annotations)?;
                let value = self.fresh();
                let mut local = environment.clone();
                let parameter_ty =
                    self.parameters(&mut local, std::slice::from_ref(parameter), annotations)?;
                self.unify(&value, &parameter_ty[0], parameter.span)?;
                let action_ty = self.resolve(&action_ty);
                if let Some((action_self, input)) = monad_action_parts(&action_ty) {
                    let context = expected.map(|ty| self.resolve(ty));
                    let context = context.as_ref().and_then(monad_action_parts);
                    let target = if self.knows_monad_family(action_self)
                        || annotations
                            .values()
                            .any(|ty| self.resolve(ty) == *action_self)
                        || environment.values().any(|scheme| {
                            monad_action_parts(&self.resolve(&scheme.ty))
                                .is_some_and(|(target, _)| target == action_self)
                        }) {
                        action_self
                    } else if let Some((target, _)) = context
                        && self.knows_monad_family(target)
                    {
                        target
                    } else {
                        return Err(self.error(
                            span,
                            "ambiguous generic let*: annotate the input as Monad.Action with a known family or declare an explicit Monad bound",
                        ));
                    };
                    if !self.knows_monad_family(target) {
                        self.inferred_monad_targets.push(target.clone());
                    }
                    self.obligations.push(traits::Obligation {
                        predicate: Predicate {
                            trait_name: "Core.Monad.Monad".into(),
                            self_type: target.clone(),
                            arguments: Vec::new(),
                            associated: BTreeMap::new(),
                        },
                        span,
                    });
                    let action_family = |payload: &Type| Type::Named {
                        name: traits::projection_name("Core.Monad.Monad", "Action"),
                        arguments: vec![target.clone(), payload.clone()],
                    };
                    self.unify(&value, input, parameter.span)?;
                    self.unify(&action_ty, &action_family(input), action.span)?;
                    let result_context = context.map(|(_, output)| action_family(output));
                    let body_type = self.expression_in_context(
                        &local,
                        body,
                        annotations,
                        result_context.as_ref(),
                    )?;
                    let body_type = self.resolve(&body_type);
                    let Some((_, output)) =
                        monad_action_parts(result_context.as_ref().unwrap_or(&body_type))
                    else {
                        return Err(self.error(
                            body.span,
                            "generic let* continuation must return a Monad.Action",
                        ));
                    };
                    let result = action_family(output);
                    self.unify(&body_type, &result, body.span)?;
                    self.bind_methods.insert(span, BindTarget::Generic);
                    self.expression_types.insert(span, result.clone());
                    return Ok(result);
                }
                let result = self.expression(&local, body, annotations)?;
                let output = self.fresh();
                let instance = self.select_monad(&action_ty, &result, span)?;
                let action_type = Type::Named {
                    name: instance.target.clone(),
                    arguments: vec![value.clone()],
                };
                let result_type = Type::Named {
                    name: instance.target.clone(),
                    arguments: vec![output],
                };
                self.unify(&action_ty, &action_type, action.span)?;
                self.unify(&result, &result_type, body.span)?;
                let method = self.instantiate(&Scheme {
                    variables: instance.variables,
                    ty: instance.bind_type,
                    constructor: None,
                    predicates: Vec::new(),
                });
                let expected = Type::function(
                    action_type,
                    Type::once(Type::once(value, result_type.clone()), result_type),
                );
                self.unify(&method, &expected, span)?;
                self.bind_methods
                    .insert(span, BindTarget::Concrete(instance.bind));
                Ok(self.resolve(&result))
            }
            ExprKind::Match { value, arms } => {
                self.match_expression(environment, value, arms, annotations, span, expected)
            }
            ExprKind::If {
                condition,
                then_branch,
                else_branch,
            } => {
                let condition_type = self.expression(environment, condition, annotations)?;
                self.unify(&condition_type, &Type::named("Bool"), condition.span)?;
                let result = expected.cloned().unwrap_or_else(|| self.fresh());
                let then_type =
                    self.expression_expected(environment, then_branch, annotations, &result)?;
                self.expression_expected(environment, else_branch, annotations, &result)?;
                Ok(self.resolve(&then_type))
            }
            ExprKind::Unary { operator, operand } => {
                if operator == "&" {
                    let inner = self.expression(environment, operand, annotations)?;
                    return Ok({
                        let ty = Type::Named {
                            name: "@ref".into(),
                            arguments: vec![inner],
                        };
                        self.expression_types.insert(span, ty.clone());
                        ty
                    });
                }
                if operator == "*" {
                    let operand_type = self.expression(environment, operand, annotations)?;
                    let inner = self.fresh();
                    self.unify(
                        &operand_type,
                        &Type::Named {
                            name: "@ref".into(),
                            arguments: vec![inner.clone()],
                        },
                        span,
                    )?;
                    let ty = self.resolve(&inner);
                    self.expression_types.insert(span, ty.clone());
                    return Ok(ty);
                }
                if operator != "+" && operator != "-" {
                    return Err(
                        self.error(span, format!("unsupported unary operator `{operator}`"))
                    );
                }
                let ty = self.expression(environment, operand, annotations)?;
                if operator == "-" {
                    let ty = self.operator_type(operator, ty, None, span)?;
                    self.expression_types.insert(span, ty.clone());
                    return Ok(ty);
                }
                self.restrict_numeric(&ty, crate::numeric::NUMBERS, operand.span)?;
                Ok(self.resolve(&ty))
            }
            ExprKind::Binary {
                operator,
                left,
                right,
            } => {
                let boolean = match operator.as_str() {
                    "+" | "-" | "*" | "/" | "=" | "<>" | "<" | ">" | "<=" | ">=" => false,
                    "&&" | "||" => true,
                    _ => {
                        return Err(
                            self.error(span, format!("unsupported binary operator `{operator}`"))
                        );
                    }
                };
                let left_type = self.expression(environment, left, annotations)?;
                let right_type = self.expression(environment, right, annotations)?;
                if boolean {
                    self.unify(&left_type, &Type::named("Bool"), left.span)?;
                    self.unify(&right_type, &Type::named("Bool"), right.span)?;
                } else {
                    let ty = self.operator_type(operator, left_type, Some(right_type), span)?;
                    self.expression_types.insert(span, ty.clone());
                    return Ok(ty);
                }
                Ok(Type::named("Bool"))
            }
            ExprKind::Annotated {
                expression,
                annotation,
            } => {
                let annotation_type = self.annotation(annotation, annotations)?;
                if let Some(expected) = expected {
                    self.unify(&annotation_type, expected, annotation.span)?;
                }
                self.expression_expected(environment, expression, annotations, &annotation_type)
            }
        }?;
        self.expression_types.insert(span, ty.clone());
        Ok(ty)
    }
}

fn is_function(expression: &Expr) -> bool {
    match &expression.kind {
        ExprKind::Function { .. } => true,
        ExprKind::Annotated { expression, .. } => is_function(expression),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::Type;

    fn types(source: &str) -> Vec<String> {
        crate::check(source)
            .unwrap()
            .bindings
            .into_iter()
            .map(|binding| binding.ty.to_string())
            .collect()
    }

    fn rejects(source: &str, message: &str) {
        let error = crate::check(source).unwrap_err();
        assert!(error.message.contains(message), "{source}\n{error}");
        assert!(error.span.start <= error.span.end && error.span.end <= source.len());
    }

    #[test]
    fn literal_and_arithmetic_types() {
        assert_eq!(
            types("let a = 1 + 2 * 3\nlet b = true\nlet c = \"λ\"\nlet d = 'x'\nlet e = ()"),
            ["I32", "Bool", "String", "Char", "Unit"]
        );
        assert_eq!(
            types("let compare x y = x <= y\nlet negative x = -x\nlet both a b = a && b"),
            [
                "'a -> 'b -> Bool",
                "'a -> Core.Ops.Neg.Output<'a>",
                "Bool -> Bool -> Bool"
            ]
        );
    }

    #[test]
    fn polymorphic_identity_has_independent_instantiations() {
        assert_eq!(
            types("let id x = x\nlet a = id 1\nlet b = id true\nlet c = id \"text\""),
            ["'a -> 'a", "I32", "Bool", "String"]
        );
    }

    #[test]
    fn local_let_polymorphism_and_higher_order_functions() {
        assert_eq!(
            types("let x = let id x = x in let ignored = id true in id 1"),
            ["I32"]
        );
        assert_eq!(
            types("let compose f g x = f (g x)"),
            ["('a -> 'b) -> ('c -> 'a) -> 'c -> 'b"]
        );
    }

    #[test]
    fn parameters_and_captured_variables_are_not_generalized() {
        rejects("let bad f = let a = f 1 in f true", "type mismatch");
        rejects(
            "let bad x = let f y = x in let a = f 1 + 1 in if f true then 1 else 2",
            "type mismatch",
        );
        assert_eq!(types("let keep x = let f y = x in f"), ["'a -> 'b -> 'a"]);
    }

    #[test]
    fn occurs_check_rejects_self_application() {
        rejects("let bad x = x x", "infinite type");
        rejects("let rec bad x = bad (fun y -> x)", "infinite type");
    }

    #[test]
    fn recursion_is_monomorphic_within_its_definition() {
        assert_eq!(
            types("let rec factorial n = if n = 0 then 1 else n * factorial (n - 1)"),
            ["I32 -> I32"]
        );
        assert_eq!(types("let rec loop = fun x -> loop x"), ["'a -> 'b"]);
        rejects(
            "let rec bad x = if true then bad 1 else bad true",
            "type mismatch",
        );
        rejects("let rec x = x", "recursive bindings must define functions");
    }

    #[test]
    fn annotations_constrain_parameters_results_and_expressions() {
        assert_eq!(
            types(
                "let id (x : 'a) : 'a = x\nlet add (x : I32) : I32 = x + 1\nlet a = (true : Bool)"
            ),
            ["'a -> 'a", "I32 -> I32", "Bool"]
        );
        rejects("let f (x : I32) : Bool = x", "type mismatch");
        rejects("let x = (true : I32)", "type mismatch");
        rejects(
            "let f (x : 'a) (y : 'a) = if x then y + 1 else 0",
            "type mismatch",
        );
    }

    #[test]
    fn annotation_variables_are_local_to_each_binding() {
        assert_eq!(
            types("let a (x : 'a) = x + 1\nlet b (x : 'a) = if x then 1 else 0"),
            ["I32 -> I32", "Bool -> I32"]
        );
    }

    #[test]
    fn constructors_and_arity_are_checked() {
        rejects("let f (x : Missing) = x", "unknown type");
        rejects(
            "type IO<'a> = IO of (Unit -> 'a)\nlet f (x : IO) = x",
            "expects 1 type argument",
        );
        rejects("let f (x : I32<Bool>) = x", "expects 0 type argument");
        assert_eq!(
            types("type IO<'a> = IO of (Unit -> 'a)\nlet f (x : IO<IO<Unit>>) = x"),
            ["Standalone.IO<Standalone.IO<Unit>> -> Standalone.IO<Standalone.IO<Unit>>"]
        );
        assert_eq!(
            types("let f (x : IOVar<I32>) (y : MVar<Bool>) = y"),
            ["IOVar<I32> -> MVar<Bool> -> MVar<Bool>"]
        );
    }

    #[test]
    fn function_type_annotations() {
        assert_eq!(
            types("let apply (f : I32 -> Bool) x = f x"),
            ["(I32 -> Bool) -> I32 -> Bool"]
        );
        rejects("let x : I32 -> Bool = fun x -> x + 1", "type mismatch");
    }

    #[test]
    fn lexical_scopes_shadow_without_leaking() {
        assert_eq!(
            types("let x = 1\nlet y = let x = true in x\nlet z = x + 1\nlet x = x + 2"),
            ["I32", "Bool", "I32", "I32"]
        );
        rejects(
            "let x = let hidden = 1 in hidden\nlet y = hidden",
            "unbound value `hidden`",
        );
        rejects("let x = x", "unbound value `x`");
        rejects("let x = later\nlet later = 1", "unbound value `later`");
    }

    #[test]
    fn duplicate_parameters_are_diagnosed_but_wildcards_can_repeat() {
        rejects("let f x x = x", "duplicate parameter");
        assert_eq!(types("let f _ _ = 1"), ["'a -> 'b -> I32"]);
    }

    #[test]
    fn branches_conditions_calls_and_operators_are_checked() {
        rejects("let x = if 1 then 2 else 3", "type mismatch");
        rejects("let x = if true then 1 else false", "type mismatch");
        rejects("let x = 1 true", "type mismatch");
        rejects("let x = true + 1", "type mismatch");
        rejects("let x = 1 && true", "type mismatch");
        rejects("let equal f = (fun x -> x) = f", "function targets");
    }

    #[test]
    fn main_is_an_io_unit_action_not_a_function_or_pure_result() {
        rejects("let main = 1", "type mismatch");
        rejects("let main x = x", "main must be an IO<Unit> action binding");
        // Divergence can inhabit any result type; this checks only its type,
        // not termination or the existence of a runtime.
        assert_eq!(
            types("let rec loop x = loop x\nlet main = loop ()"),
            ["'a -> 'b", "IO<Unit>"]
        );
    }

    #[test]
    fn io_handles_cannot_be_unwrapped_by_pure_identity() {
        rejects(
            "type IO<'a> = IO of (Unit -> 'a)\nlet run (action : IO<I32>) : I32 = action",
            "type mismatch",
        );
        rejects("let read (cell : IOVar<I32>) : I32 = cell", "type mismatch");
        rejects("let x = unsafe_perform_io action", "unbound value");
    }

    #[test]
    fn unsupported_imports_and_paths_are_explicit_errors() {
        rejects("open Module", "module loading");
        rejects("open rust Rayon.Prelude", "Rust imports");
        rejects("let x = Module.value", "unbound value `Module.value`");
        rejects("let f (x : Module.Value) = x", "unknown type");
    }

    #[test]
    fn errors_point_to_the_offending_expression() {
        let source = "let x = 1 + true";
        let error = crate::check(source).unwrap_err();
        assert_eq!(&source[error.span.start..error.span.end], "1 + true");
    }

    #[test]
    fn example_and_empty_library_modules_check_without_main() {
        assert_eq!(
            types(include_str!("../../../examples/Math.arem")),
            ["'a -> 'b -> Core.Ops.Add.Output<'a, 'b>", "I32 -> I32"]
        );
        assert!(crate::check("").unwrap().bindings.is_empty());
    }

    #[test]
    fn displayed_type_variables_are_canonical_not_allocation_ids() {
        let ty = Type::function(
            Type::Variable(99),
            Type::function(Type::Variable(3), Type::Variable(99)),
        );
        assert_eq!(ty.to_string(), "'a -> 'b -> 'a");
    }

    #[test]
    fn in_memory_check_uses_the_same_implicit_prelude_and_opt_out() {
        assert_eq!(types("let answer = min (abs (-42)) 100"), ["I32"]);
        rejects(
            "unopen Core.Prelude\nlet answer = min 1 2",
            "unbound value `min`",
        );
        assert_eq!(
            types("unopen Core.Prelude\nopen Core.Cmp\nlet answer = min 1 2"),
            ["I32"]
        );
    }

    #[test]
    fn environment_substitutions_prevent_overgeneralization() {
        rejects(
            "let bad x = let y z = x z in let a = y 1 in y true",
            "type mismatch",
        );
        rejects(
            "let bad f = let x = f () in let a = x 1 in x true",
            "type mismatch",
        );
    }
}
