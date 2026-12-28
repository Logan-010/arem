//! Syntax only: type/effect checking and Rust lowering are separate passes.

use crate::lexer::Span;
use crate::numeric::NumericLiteral;
use std::collections::BTreeSet;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Module {
    pub items: Vec<Item>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    Open {
        /// When true the selected names also join this module's public surface.
        public: bool,
        rust: bool,
        path: Vec<String>,
        selectors: Option<Vec<ImportSelector>>,
        span: Span,
    },
    Unopen {
        path: Vec<String>,
        selectors: Option<Vec<ImportSelector>>,
        span: Span,
    },
    /// A value binding, or a mutual recursive group when `rec` binds several
    /// members joined by `and`.
    Let(Vec<Binding>),
    Test(TestDeclaration),
    Type(TypeDeclaration),
    Foreign(ForeignDeclaration),
    ForeignMacro(ForeignMacroDeclaration),
    Trait(TraitDeclaration),
    Impl(Implementation),
}

impl Item {
    pub fn span(&self) -> Span {
        match self {
            Self::Open { span, .. } | Self::Unopen { span, .. } => *span,
            Self::Let(values) => {
                let first = values.first().expect("let group");
                let last = values.last().expect("let group");
                Span {
                    start: first.span.start,
                    end: last.span.end,
                }
            }
            Self::Type(value) => value.span,
            Self::Test(value) => value.span,
            Self::Foreign(value) => value.span,
            Self::ForeignMacro(value) => value.span,
            Self::Trait(value) => value.span,
            Self::Impl(value) => value.span,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestDeclaration {
    pub name: String,
    pub body: Expr,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportSelector {
    pub name: String,
    /// None selects the name itself; Some selects only these constructors.
    pub constructors: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeDeclaration {
    pub rust_attributes: Vec<RustAttribute>,
    pub public: bool,
    pub name: String,
    pub name_span: Span,
    pub lifetimes: Vec<String>,
    pub parameters: Vec<String>,
    /// Pairs of parameter indices in declaration order: the first outlives the second.
    pub outlives: Vec<(usize, usize)>,
    pub opaque: bool,
    pub constructors: Vec<ConstructorDeclaration>,
    pub fields: Option<Vec<FieldDeclaration>>,
    pub rust: Option<String>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldDeclaration {
    pub rust_attributes: Vec<RustAttribute>,
    pub public: bool,
    pub name: String,
    pub ty: Type,
    pub callable_lifetime: Option<String>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordField<T> {
    pub name: String,
    pub value: T,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConstructorDeclaration {
    pub rust_attributes: Vec<RustAttribute>,
    pub name: String,
    pub payload: Option<Type>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RustAttribute {
    pub span: Span,
    pub kind: RustAttributeKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RustAttributeKind {
    Derive(Vec<String>),
    Attribute {
        path: String,
        /// Balanced, normalized Rust token stream inside the parentheses.
        arguments: Option<String>,
    },
}

impl RustAttribute {
    pub(crate) fn paths(&self) -> &[String] {
        match &self.kind {
            RustAttributeKind::Derive(paths) => paths,
            RustAttributeKind::Attribute { path, .. } => std::slice::from_ref(path),
        }
    }
}

impl TypeDeclaration {
    pub(crate) fn all_rust_attributes(&self) -> impl Iterator<Item = &RustAttribute> {
        self.rust_attributes
            .iter()
            .chain(
                self.fields
                    .iter()
                    .flatten()
                    .flat_map(|field| &field.rust_attributes),
            )
            .chain(
                self.constructors
                    .iter()
                    .flat_map(|variant| &variant.rust_attributes),
            )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchArm {
    pub pattern: Pattern,
    pub guard: Option<Expr>,
    pub body: Expr,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pattern {
    pub kind: PatternKind,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PatternKind {
    Tuple(Vec<Pattern>),
    Record(Vec<RecordField<Pattern>>),
    Constructor {
        path: Vec<String>,
        payload: Option<Box<Pattern>>,
    },
    Binding(Parameter),
    Literal(PatternLiteral),
    Annotated {
        pattern: Box<Pattern>,
        annotation: Type,
    },
    Alias {
        name: String,
        pattern: Box<Pattern>,
    },
    Alternatives(Vec<Pattern>),
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum PatternLiteral {
    Number(NumericLiteral),
    String(String),
    Character(char),
    Boolean(bool),
    Unit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForeignDeclaration {
    pub public: bool,
    pub pure: bool,
    pub asynchronous: bool,
    pub name: String,
    pub name_span: Span,
    pub type_parameters: Vec<GenericParameter>,
    pub signature: Type,
    pub rust: String,
    pub span: Span,
}

impl Expr {
    pub(crate) fn application_parts(&self) -> (&Self, Vec<&Self>) {
        let mut callee = self;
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
        arguments.reverse();
        (callee, arguments)
    }
}

/// Trust level of a foreign Rust macro: the compiler never sees inside the
/// expansion, so the declared level is the effect/trust boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MacroTrust {
    /// The expansion has no effects; it may not produce a Core.IO.IO action.
    Pure,
    /// The expansion may observe shared state but respects Arem's guarantees.
    Safe,
    /// The expansion may do anything; it is recorded as explicitly unsafe.
    Unsafe,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForeignMacroDeclaration {
    pub name: String,
    pub rust: String,
    pub trust: MacroTrust,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TraitDeclaration {
    pub public: bool,
    pub name: String,
    pub parameters: Vec<String>,
    pub rust: Option<String>,
    pub method_rust: Vec<(String, String)>,
    pub associated: Vec<AssociatedTypeDeclaration>,
    pub methods: Vec<(String, Type)>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssociatedTypeDeclaration {
    pub name: String,
    pub parameters: Vec<String>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssociatedTypeBinding {
    pub name: String,
    pub parameters: Vec<String>,
    pub value: Type,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Implementation {
    pub foreign: bool,
    pub parameters: Vec<String>,
    pub trait_path: Vec<String>,
    pub trait_arguments: Vec<Type>,
    pub target: Type,
    pub associated: Vec<AssociatedTypeBinding>,
    pub methods: Vec<Binding>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TraitBound {
    pub path: Vec<String>,
    pub arguments: Vec<Type>,
    pub associated: Vec<(String, Type)>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GenericParameter {
    pub name: String,
    pub lifetime: bool,
    pub bounds: Vec<TraitBound>,
    pub outlives: Vec<(String, Span)>,
    /// Includes the type variable and its bounds, but not commas or angle brackets.
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    pub public: bool,
    pub name: String,
    pub name_span: Span,
    pub recursive: bool,
    pub type_parameters: Vec<GenericParameter>,
    /// Pairs of parameter indices in declaration order: the first outlives the second.
    pub outlives: Vec<(usize, usize)>,
    /// Parameter patterns: bare names keep the `Binding(Parameter)` shape.
    pub parameters: Vec<Pattern>,
    /// For a function binding this annotates the result, not its parameters.
    pub annotation: Option<Type>,
    pub value: Box<Expr>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parameter {
    pub name: String,
    pub annotation: Option<Type>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Type {
    pub kind: TypeKind,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypeKind {
    Product(Vec<Type>),
    Borrowed {
        lifetime: Option<String>,
        inner: Box<Type>,
    },
    Named {
        path: Vec<String>,
        arguments: Vec<Type>,
    },
    Variable(String),
    Function {
        argument: Box<Type>,
        result: Box<Type>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Expr {
    pub kind: ExprKind,
    pub span: Span,
}

impl Expr {
    /// A dotted spelling may still name an imported value rather than a field.
    pub(crate) fn value_path(&self) -> Option<Vec<String>> {
        match &self.kind {
            ExprKind::Name(path) => Some(path.clone()),
            ExprKind::Field { value, name } => {
                let mut path = value.value_path()?;
                path.push(name.clone());
                Some(path)
            }
            _ => None,
        }
    }
}

/// Collect the names this pattern binds, including alias names and every
/// nested binding. Alternatives bind the same names, so the union is used.
pub fn pattern_binding_names(pattern: &Pattern, names: &mut BTreeSet<String>) {
    match &pattern.kind {
        PatternKind::Tuple(elements) => {
            for element in elements {
                pattern_binding_names(element, names);
            }
        }
        PatternKind::Binding(parameter) => {
            names.insert(parameter.name.clone());
        }
        PatternKind::Alias { name, pattern } => {
            names.insert(name.clone());
            pattern_binding_names(pattern, names);
        }
        PatternKind::Alternatives(alternatives) => {
            for alternative in alternatives {
                pattern_binding_names(alternative, names);
            }
        }
        PatternKind::Record(fields) => {
            for field in fields {
                pattern_binding_names(&field.value, names);
            }
        }
        PatternKind::Constructor {
            payload: Some(pattern),
            ..
        }
        | PatternKind::Annotated { pattern, .. } => pattern_binding_names(pattern, names),
        _ => (),
    }
}

/// Collect the names this expression references that are not bound inside it.
/// `in_scope` reports whether a dotted name refers to an in-scope value,
/// which distinguishes value field access from record projection. Nested
/// bindings (function parameters, `let`, match arms) remove the names they
/// shadow from the result.
pub(crate) fn free_names(
    expression: &Expr,
    in_scope: &dyn Fn(&str) -> bool,
    names: &mut BTreeSet<String>,
) {
    fn binding_names(
        binding: &Binding,
        in_scope: &dyn Fn(&str) -> bool,
        names: &mut BTreeSet<String>,
    ) {
        free_names(&binding.value, in_scope, names);
        let mut bound = BTreeSet::new();
        for parameter in &binding.parameters {
            pattern_binding_names(parameter, &mut bound);
        }
        for name in bound {
            names.remove(&name);
        }
        if binding.recursive {
            names.remove(&binding.name);
        }
    }
    match &expression.kind {
        ExprKind::Tuple(elements) => {
            for element in elements {
                free_names(element, in_scope, names);
            }
        }
        ExprKind::Name(path) => {
            names.insert(path.join("."));
        }
        ExprKind::Field { value, .. } => {
            if let Some(path) = expression.value_path()
                && in_scope(&path.join("."))
            {
                names.insert(path.join("."));
            } else {
                free_names(value, in_scope, names);
            }
        }
        ExprKind::Function {
            parameters, body, ..
        } => {
            free_names(body, in_scope, names);
            let mut bound = BTreeSet::new();
            for parameter in parameters {
                pattern_binding_names(parameter, &mut bound);
            }
            for name in bound {
                names.remove(&name);
            }
        }
        ExprKind::Let { bindings, body } => {
            free_names(body, in_scope, names);
            for binding in bindings {
                names.remove(&binding.name);
                binding_names(binding, in_scope, names);
            }
        }
        ExprKind::LetBind {
            parameter,
            action,
            body,
        } => {
            free_names(body, in_scope, names);
            let mut bound = BTreeSet::new();
            pattern_binding_names(parameter, &mut bound);
            for name in bound {
                names.remove(&name);
            }
            free_names(action, in_scope, names);
        }
        ExprKind::LetPattern {
            pattern,
            value,
            body,
        } => {
            free_names(body, in_scope, names);
            let mut bound = BTreeSet::new();
            pattern_binding_names(pattern, &mut bound);
            for name in bound {
                names.remove(&name);
            }
            free_names(value, in_scope, names);
        }
        ExprKind::Apply { function, argument } => {
            free_names(function, in_scope, names);
            free_names(argument, in_scope, names);
        }
        ExprKind::Record { base, fields } => {
            if let Some(base) = base {
                free_names(base, in_scope, names);
            }
            for field in fields {
                free_names(&field.value, in_scope, names);
            }
        }
        ExprKind::If {
            condition,
            then_branch,
            else_branch,
        } => {
            for expression in [condition, then_branch, else_branch] {
                free_names(expression, in_scope, names);
            }
        }
        ExprKind::Match { value, arms } => {
            free_names(value, in_scope, names);
            for arm in arms {
                let mut arm_names = BTreeSet::new();
                free_names(&arm.body, in_scope, &mut arm_names);
                if let Some(guard) = &arm.guard {
                    free_names(guard, in_scope, &mut arm_names);
                }
                let mut bound = BTreeSet::new();
                pattern_binding_names(&arm.pattern, &mut bound);
                names.extend(arm_names.difference(&bound).cloned());
            }
        }
        ExprKind::Unary { operand, .. } | ExprKind::Async(operand) | ExprKind::Await(operand) => {
            free_names(operand, in_scope, names)
        }
        ExprKind::Annotated { expression, .. } => free_names(expression, in_scope, names),
        ExprKind::Binary { left, right, .. } => {
            free_names(left, in_scope, names);
            free_names(right, in_scope, names);
        }
        _ => (),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExprKind {
    Tuple(Vec<Expr>),
    Record {
        base: Option<Box<Expr>>,
        fields: Vec<RecordField<Expr>>,
    },
    Field {
        value: Box<Expr>,
        name: String,
    },
    Number(NumericLiteral),
    String(String),
    Character(char),
    Boolean(bool),
    Unit,
    Async(Box<Expr>),
    Await(Box<Expr>),
    Name(Vec<String>),
    Apply {
        function: Box<Expr>,
        argument: Box<Expr>,
    },
    Function {
        once: bool,
        parameters: Vec<Pattern>,
        body: Box<Expr>,
    },
    Let {
        /// A local binding, or a mutual recursive group when `rec` binds
        /// several members joined by `and`.
        bindings: Vec<Binding>,
        body: Box<Expr>,
    },
    LetBind {
        parameter: Pattern,
        action: Box<Expr>,
        body: Box<Expr>,
    },
    LetPattern {
        pattern: Pattern,
        value: Box<Expr>,
        body: Box<Expr>,
    },
    Match {
        value: Box<Expr>,
        arms: Vec<MatchArm>,
    },
    If {
        condition: Box<Expr>,
        then_branch: Box<Expr>,
        else_branch: Box<Expr>,
    },
    Unary {
        operator: String,
        operand: Box<Expr>,
    },
    Binary {
        operator: String,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Annotated {
        expression: Box<Expr>,
        annotation: Type,
    },
}
