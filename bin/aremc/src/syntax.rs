//! Syntax only: type/effect checking and Rust lowering are separate passes.

use crate::lexer::Span;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Module {
    pub items: Vec<Item>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    Open {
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
    pub parameters: Vec<String>,
    pub opaque: bool,
    pub constructor: Option<String>,
    pub payload: Option<Type>,
    pub rust: Option<String>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForeignDeclaration {
    pub public: bool,
    pub name: String,
    pub signature: Type,
    pub rust: String,
    pub throws: Option<Type>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TraitDeclaration {
    pub public: bool,
    pub name: String,
    pub associated: String,
    pub methods: Vec<(String, Type)>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Implementation {
    pub parameters: Vec<String>,
    pub trait_path: Vec<String>,
    pub target: Type,
    pub associated: String,
    pub parameter: String,
    pub action: Type,
    pub methods: Vec<Binding>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    pub public: bool,
    pub name: String,
    pub recursive: bool,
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExprKind {
    Integer(i64),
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
    MatchWrapper {
        value: Box<Expr>,
        constructor: Vec<String>,
        parameter: Parameter,
        body: Box<Expr>,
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
