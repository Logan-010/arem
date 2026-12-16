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
        span: Span,
    },
    Let(Binding),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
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
