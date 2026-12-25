//! Syntax only: type/effect checking and Rust lowering are separate passes.

use crate::lexer::Span;
use crate::numeric::NumericLiteral;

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
    Let(Binding),
    Type(TypeDeclaration),
    Foreign(ForeignDeclaration),
    Trait(TraitDeclaration),
    Impl(Implementation),
}

impl Item {
    pub fn span(&self) -> Span {
        match self {
            Self::Open { span, .. } | Self::Unopen { span, .. } => *span,
            Self::Let(value) => value.span,
            Self::Type(value) => value.span,
            Self::Foreign(value) => value.span,
            Self::Trait(value) => value.span,
            Self::Impl(value) => value.span,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportSelector {
    pub name: String,
    /// None selects the name itself; Some selects only these constructors.
    pub constructors: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeDeclaration {
    pub public: bool,
    pub name: String,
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
    pub name: String,
    pub payload: Option<Type>,
    pub span: Span,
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
    pub name: String,
    pub signature: Type,
    pub rust: String,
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
    pub recursive: bool,
    pub type_parameters: Vec<GenericParameter>,
    /// Pairs of parameter indices in declaration order: the first outlives the second.
    pub outlives: Vec<(usize, usize)>,
    pub parameters: Vec<Parameter>,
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
    Name(Vec<String>),
    Apply {
        function: Box<Expr>,
        argument: Box<Expr>,
    },
    Function {
        once: bool,
        parameters: Vec<Parameter>,
        body: Box<Expr>,
    },
    Let {
        binding: Binding,
        body: Box<Expr>,
    },
    LetBind {
        parameter: Parameter,
        action: Box<Expr>,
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
