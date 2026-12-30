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

mod bindings;
mod constraints;
mod declarations;
mod expressions;
mod imports;
mod module;
mod numbers;
mod operators;
mod patterns;
mod records;
#[cfg(test)]
mod tests;
mod traits;
pub use declarations::{
    DefinedField, DefinedType, MethodRef, MonadInstance, RustMethod, SourceLocation,
    TraitDefinition,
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

    pub(crate) fn worker_result(&self) -> Option<&Type> {
        match self {
            Self::Named { name, arguments } if name == "Std.Concurrent.Worker" => arguments.first(),
            _ => None,
        }
    }

    /// Display the first `count` callable arguments with the same type
    /// variable names as the full signature.
    pub fn display_arguments(&self, count: usize) -> Vec<String> {
        let mut names = BTreeMap::new();
        let mut ty = self;
        let mut arguments = Vec::new();
        for _ in 0..count {
            let Some((argument, result, _)) = ty.callable_parts() else {
                break;
            };
            let mut text = String::new();
            argument.format(&mut text, &mut names, false).unwrap();
            arguments.push(text);
            ty = result;
        }
        arguments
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
        f: &mut impl fmt::Write,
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

pub(crate) fn pure_signature(
    ty: &Type,
    types: &BTreeMap<String, DefinedType>,
    no_std: bool,
    hosted_prefix: &str,
) -> Option<(String, String)> {
    fn native(
        ty: &Type,
        types: &BTreeMap<String, DefinedType>,
        no_std: bool,
        hosted_prefix: &str,
    ) -> Option<String> {
        let Type::Named { name, arguments } = ty else {
            return None;
        };
        let native_arg = |ty| native(ty, types, no_std, hosted_prefix);
        if name == "@ref" {
            return match arguments.as_slice() {
                [referent] => Some(format!("&{}", native_arg(referent)?)),
                _ => None,
            };
        }
        if name == "@tuple" {
            let fields = arguments
                .iter()
                .map(native_arg)
                .collect::<Option<Vec<_>>>()?;
            return Some(format!("({})", fields.join(", ")));
        }
        let path = if name == crate::stdlib::RESULT_TYPE {
            Some("core::result::Result")
        } else {
            types.get(name).and_then(|ty| ty.rust.as_deref())
        };
        if let Some(path) = path {
            let prefix = if crate::stdlib::local_hosted_type(path) {
                hosted_prefix
            } else {
                "::"
            };
            let arguments = arguments
                .iter()
                .map(native_arg)
                .collect::<Option<Vec<_>>>()?;
            return Some(if arguments.is_empty() {
                format!("{prefix}{path}")
            } else {
                format!("{prefix}{path}<{}>", arguments.join(", "))
            });
        }
        if !arguments.is_empty() {
            return None;
        }
        if name == "String" {
            return Some(format!(
                "::{}::string::String",
                if no_std { "alloc" } else { "std" }
            ));
        }
        Some(crate::stdlib::builtin_type(name)?.native_rust?.into())
    }
    let Type::Function(argument, result) = ty else {
        return None;
    };
    Some((
        native(argument, types, no_std, hosted_prefix)?,
        native(result, types, no_std, hosted_prefix)?,
    ))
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
    /// Resolved declaration locations for source references (also used by editors).
    pub references: BTreeMap<Span, SourceLocation>,
    pub checked_patterns: BTreeMap<Span, CheckedPattern>,
    pub(crate) async_captures: BTreeMap<Span, BTreeMap<String, Type>>,
    pub(crate) unsafe_scopes: BTreeSet<Span>,
    pub types: BTreeMap<String, DefinedType>,
    pub type_exports: BTreeMap<String, String>,
    pub type_names: BTreeMap<Span, String>,
    pub trait_exports: BTreeMap<String, String>,
    pub bind_methods: BTreeMap<Span, BindTarget>,
    pub trait_methods: BTreeMap<Span, MethodRef>,
    pub trait_method_locations: BTreeMap<String, BTreeMap<String, SourceLocation>>,
    pub generic_trait_methods: BTreeMap<Span, GenericTraitMethod>,
    pub traits: BTreeMap<String, TraitDefinition>,
    pub trait_instances: BTreeMap<(String, String, Vec<Type>), TraitInstance>,
    /// Call-site Self substitutions that are erased when Action is normalized.
    pub(crate) monad_call_arguments: BTreeMap<Span, BTreeMap<u32, Type>>,
}

impl CheckedModule {
    /// Use the source scope even when Rust bodies are inlined or moved out of line.
    pub(crate) fn within_unsafe(&self, span: Span) -> bool {
        self.unsafe_scopes
            .iter()
            .any(|scope| scope.start <= span.start && span.end <= scope.end)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BindTarget {
    Concrete(MethodRef, usize),
    Generic,
    Nested {
        io_depth: usize,
        branches: Vec<BindBranch>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BindBranch {
    Result,
    Option,
}

#[derive(Clone)]
struct Scheme {
    variables: BTreeSet<u32>,
    ty: Type,
    constructor: Option<String>,
    predicates: Vec<Predicate>,
    definition: Option<SourceLocation>,
}

impl Scheme {
    fn monomorphic(ty: Type) -> Self {
        Self {
            variables: BTreeSet::new(),
            ty,
            constructor: None,
            predicates: Vec::new(),
            definition: None,
        }
    }

    fn defined_at(mut self, definition: SourceLocation) -> Self {
        self.definition = Some(definition);
        self
    }
}

type Environment = BTreeMap<String, Scheme>;
type ModuleExports = BTreeMap<PathBuf, Environment>;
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

mod completion;
use completion::CompletionQuery;
pub use completion::{
    COMPLETION_PROBE, Completion, CompletionKind, CompletionScope, CompletionSite,
};
pub(crate) use completion::{complete_exports, complete_project};

pub fn check(module: &Module) -> Result<CheckedModule, Diagnostic> {
    crate::project::check_module(module.clone())
}

pub(crate) fn check_project(
    project: &Project,
    check_main: bool,
) -> Result<BTreeMap<PathBuf, CheckedModule>, ProjectError> {
    // A shared allocator prevents type-variable ID collisions between files.
    let mut inferencer = Inferencer::default();
    inferencer.project(project, check_main)
}

impl Inferencer {
    fn project(
        &mut self,
        project: &Project,
        check_main: bool,
    ) -> Result<BTreeMap<PathBuf, CheckedModule>, ProjectError> {
        self.project_with_exports(project, check_main)
            .map(|(checked, _)| checked)
    }

    fn project_with_exports(
        &mut self,
        project: &Project,
        check_main: bool,
    ) -> Result<(BTreeMap<PathBuf, CheckedModule>, ModuleExports), ProjectError> {
        let mut exports = ModuleExports::new();
        let mut checked: BTreeMap<PathBuf, CheckedModule> = BTreeMap::new();
        for path in &project.order {
            let module = &project.modules[path];
            self.module_path = path.clone();
            self.core_module = module
                .bundled_id
                .as_ref()
                .is_some_and(|id| id.starts_with("Core"));
            let relative = module
                .bundled_id
                .as_deref()
                .unwrap_or_else(|| path.strip_prefix(&project.source_root).unwrap_or(path));
            self.module_name = relative
                .with_extension("")
                .to_string_lossy()
                .replace(['/', std::path::MAIN_SEPARATOR], ".");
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
            let (result, module_exports) = self
                .module(
                    &module.syntax,
                    &imports,
                    &type_imports,
                    &trait_imports,
                    check_main && path == &project.entry,
                )
                .map_err(|diagnostic| module.error(diagnostic))?;
            exports.insert(path.clone(), module_exports);
            checked.insert(path.clone(), result);
        }
        Ok((checked, exports))
    }
}

#[derive(Default)]
struct Inferencer {
    completion: Option<CompletionQuery>,
    next_variable: u32,
    substitutions: BTreeMap<u32, Type>,
    expression_types: BTreeMap<Span, Type>,
    binding_types: BTreeMap<Span, Type>,
    references: BTreeMap<Span, SourceLocation>,
    type_definitions: BTreeMap<String, SourceLocation>,
    trait_definitions: BTreeMap<String, SourceLocation>,
    trait_method_locations: BTreeMap<String, BTreeMap<String, SourceLocation>>,
    binding_outlives: BTreeMap<Span, Vec<(Type, Type)>>,
    checked_patterns: BTreeMap<Span, CheckedPattern>,
    numeric_constraints: BTreeMap<u32, u16>,
    numeric_literals: Vec<numbers::LiteralUse>,
    projected_numbers: Vec<(Type, u16, Span)>,
    pending_matches: Vec<patterns::PendingMatch>,
    module_path: PathBuf,
    core_module: bool,
    module_name: String,
    /// Foreign macros of the module being checked: name to declared purity.
    /// Macros never join the value environment; the annotation is the contract.
    macros: BTreeMap<String, bool>,
    unsafe_scopes: BTreeSet<Span>,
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
    in_async: bool,
    async_captures: BTreeMap<Span, BTreeMap<String, Type>>,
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
        self.core_module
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
            definition: None,
        }
    }

    fn generalize_binding(
        &self,
        environment: &Environment,
        ty: &Type,
        binding: &Binding,
        runtime_selected: bool,
    ) -> Scheme {
        let mut scheme = self
            .generalize(environment, ty)
            .defined_at(self.location(binding.name_span));
        // A strict value has one storage type. A runtime-selected callable
        // value is likewise one boxed value. Leave unresolved variables
        // shared across its uses instead of instantiating them at each use.
        if scheme.ty.callable_parts().is_none() || runtime_selected {
            scheme.variables.clear();
        }
        scheme.predicates = self
            .binding_predicates
            .get(&binding.span)
            .cloned()
            .unwrap_or_default();
        scheme
    }

    /// Whether a parameterless value binding computes its callable value at
    /// runtime through `if`/`match` selection. Such a binding holds one boxed
    /// value with a single concrete callable type, so its uses share the
    /// binding's type variables. Statically known recipes (names, lambdas,
    /// partial applications, leading local lets) keep per-use specialization.
    fn runtime_selected_value_binding(&self, binding: &Binding, ty: &Type) -> bool {
        binding.parameters.is_empty()
            && ty.callable_parts().is_some()
            && Self::runtime_selected_initializer(&binding.value)
    }

    fn runtime_selected_initializer(expression: &Expr) -> bool {
        match &expression.kind {
            ExprKind::If { .. } | ExprKind::Match { .. } => true,
            ExprKind::Annotated { expression, .. } => {
                Self::runtime_selected_initializer(expression)
            }
            ExprKind::Let { body, .. } => Self::runtime_selected_initializer(body),
            _ => false,
        }
    }

    fn instantiate(&mut self, scheme: &Scheme) -> Type {
        self.instantiate_at(scheme, None)
    }

    fn instantiate_at(&mut self, scheme: &Scheme, span: Option<Span>) -> Type {
        if let (Some(span), Some(definition)) = (span, &scheme.definition) {
            self.references.insert(span, definition.clone());
        }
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

    fn location(&self, span: Span) -> SourceLocation {
        SourceLocation {
            module: self.module_path.clone(),
            span,
        }
    }
}

fn is_function(expression: &Expr) -> bool {
    match &expression.kind {
        ExprKind::Function { .. } => true,
        ExprKind::Annotated { expression, .. } => is_function(expression),
        _ => false,
    }
}
