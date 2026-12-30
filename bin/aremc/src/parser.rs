//! Parser for the initial Arem subset; unsupported syntax is diagnosed, not skipped.

use std::fmt;

use crate::lexer::{LexError, Span, Token, TokenKind, lex};
use crate::syntax::{
    AssociatedTypeBinding, AssociatedTypeDeclaration, Binding, ConstructorDeclaration, Expr,
    ExprKind, FieldDeclaration, ForeignDeclaration, ForeignMacroDeclaration, GenericParameter,
    Implementation, ImportSelector, Item, MatchArm, Module, Parameter, Pattern, PatternKind,
    PatternLiteral, RecordField, TraitBound, TraitDeclaration, Type, TypeDeclaration, TypeKind,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    pub span: Span,
    pub message: String,
}

impl From<LexError> for ParseError {
    fn from(error: LexError) -> Self {
        Self {
            span: error.span,
            message: error.message,
        }
    }
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} at bytes {}..{}",
            self.message, self.span.start, self.span.end
        )
    }
}

impl std::error::Error for ParseError {}

pub fn parse(source: &str) -> Result<Module, ParseError> {
    parse_through(source, None)
}

pub(crate) fn parse_through(source: &str, through: Option<usize>) -> Result<Module, ParseError> {
    Parser {
        tokens: lex(source)?,
        cursor: 0,
        source,
    }
    .module(through)
}

struct Parser<'a> {
    tokens: Vec<Token>,
    cursor: usize,
    source: &'a str,
}

mod items;
mod patterns;
mod types;

#[cfg(test)]
mod tests;

impl Parser<'_> {
    fn peek(&self) -> Option<&TokenKind> {
        self.tokens.get(self.cursor).map(|token| &token.kind)
    }

    fn position(&self) -> Span {
        self.tokens.get(self.cursor).map_or(
            Span {
                start: self.source.len(),
                end: self.source.len(),
            },
            |token| token.span,
        )
    }

    fn previous_end(&self) -> usize {
        self.tokens[self.cursor - 1].span.end
    }

    fn bump(&mut self) -> Result<Token, ParseError> {
        let token = self
            .tokens
            .get(self.cursor)
            .cloned()
            .ok_or_else(|| self.error("unexpected end of input"))?;
        self.cursor += 1;
        Ok(token)
    }

    fn error(&self, message: impl Into<String>) -> ParseError {
        ParseError {
            span: self.position(),
            message: message.into(),
        }
    }

    fn eat(&mut self, kind: &TokenKind) -> bool {
        if self.peek() == Some(kind) {
            self.cursor += 1;
            true
        } else {
            false
        }
    }

    fn expect(&mut self, kind: &TokenKind, description: &str) -> Result<(), ParseError> {
        if self.eat(kind) {
            Ok(())
        } else {
            Err(self.error(format!("expected {description}")))
        }
    }

    fn identifier(&mut self) -> Result<String, ParseError> {
        if let Some(TokenKind::Identifier(name)) = self.peek() {
            let name = name.clone();
            self.cursor += 1;
            Ok(name)
        } else {
            Err(self.error("expected an identifier"))
        }
    }

    fn path(&mut self) -> Result<Vec<String>, ParseError> {
        let mut path = vec![self.identifier()?];
        while self.eat(&TokenKind::Dot) {
            path.push(self.identifier()?);
        }
        Ok(path)
    }

    fn expression(&mut self, minimum: u8) -> Result<Expr, ParseError> {
        let mut left = self.prefix()?;
        loop {
            // `test` is still an ordinary value name. Only a declaration
            // header on the next line can end an expression without `;;`.
            if self.test_header()
                && self.source[self.previous_end()..self.position().start].contains('\n')
            {
                break;
            }
            // Function application binds more tightly than infix operators.
            if minimum <= 90
                && (self.starts_atom() || self.peek() == Some(&TokenKind::Operator("&".into())))
            {
                let argument = if self.peek() == Some(&TokenKind::Operator("&".into())) {
                    self.prefix()?
                } else {
                    self.atom()?
                };
                let span = Span {
                    start: left.span.start,
                    end: argument.span.end,
                };
                left = Expr {
                    kind: ExprKind::Apply {
                        function: Box::new(left),
                        argument: Box::new(argument),
                    },
                    span,
                };
                continue;
            }
            let Some((operator, precedence, right_associative)) = self.infix() else {
                break;
            };
            if precedence < minimum {
                break;
            }
            self.bump()?;
            let right = self.expression(if right_associative {
                precedence
            } else {
                precedence + 1
            })?;
            let span = Span {
                start: left.span.start,
                end: right.span.end,
            };
            left = Expr {
                kind: ExprKind::Binary {
                    operator,
                    left: Box::new(left),
                    right: Box::new(right),
                },
                span,
            };
        }
        Ok(left)
    }

    fn test_header(&self) -> bool {
        matches!(self.tokens.get(self.cursor..self.cursor + 3), Some([keyword, name, equal])
            if matches!(&keyword.kind, TokenKind::Identifier(word) if word == "test")
                && matches!(name.kind, TokenKind::Identifier(_))
                && equal.kind == TokenKind::Equal)
    }

    fn starts_atom(&self) -> bool {
        matches!(
            self.peek(),
            Some(
                TokenKind::Identifier(_)
                    | TokenKind::Number(_)
                    | TokenKind::String(_)
                    | TokenKind::Character(_)
                    | TokenKind::True
                    | TokenKind::False
                    | TokenKind::LeftParen
                    | TokenKind::LeftBrace
                    | TokenKind::Async
                    | TokenKind::Await
                    | TokenKind::Unsafe
            )
        )
    }

    fn infix(&self) -> Option<(String, u8, bool)> {
        let op = match self.peek()? {
            TokenKind::Equal => "=",
            TokenKind::Operator(op) => op,
            _ => return None,
        };
        let (precedence, right) = match op {
            "||" => (10, true),
            "&&" => (20, true),
            "=" | "<>" | "<" | ">" | "<=" | ">=" => (30, false),
            "+" | "-" => (50, false),
            "*" | "/" => (60, false),
            _ => return None,
        };
        Some((op.into(), precedence, right))
    }

    fn prefix(&mut self) -> Result<Expr, ParseError> {
        let start = self.position().start;
        let kind = if matches!(
            self.peek(),
            Some(TokenKind::LetBind | TokenKind::LetNestedBind(_))
        ) {
            let depth = match self.bump()?.kind {
                TokenKind::LetNestedBind(depth) => depth,
                _ => 1,
            };
            let parameter = self.parameter()?;
            self.expect(&TokenKind::Equal, "= after let* parameter")?;
            let action = Box::new(self.expression(0)?);
            self.expect(&TokenKind::In, "in after let* action")?;
            let body = Box::new(self.expression(0)?);
            ExprKind::LetBind {
                depth,
                parameter,
                action,
                body,
            }
        } else if self.eat(&TokenKind::Match) {
            let value = Box::new(self.expression(0)?);
            self.expect(&TokenKind::With, "with")?;
            self.eat(&TokenKind::Pipe);
            let mut arms = Vec::new();
            loop {
                let start = self.position().start;
                let pattern = self.pattern_top()?;
                let guard = if self.eat(&TokenKind::When) {
                    Some(self.expression(0)?)
                } else {
                    None
                };
                self.expect(&TokenKind::Arrow, "-> after pattern")?;
                let body = self.expression(0)?;
                arms.push(MatchArm {
                    pattern,
                    guard,
                    span: Span {
                        start,
                        end: body.span.end,
                    },
                    body,
                });
                if !self.eat(&TokenKind::Pipe) {
                    break;
                }
            }
            ExprKind::Match { value, arms }
        } else if self.peek() == Some(&TokenKind::Let) {
            if self.let_lhs_is_pattern() {
                self.expect(&TokenKind::Let, "let")?;
                let pattern = self.pattern_top()?;
                self.expect(&TokenKind::Equal, "= after destructuring pattern")?;
                let value = Box::new(self.expression(0)?);
                self.expect(&TokenKind::In, "in after local binding")?;
                let body = Box::new(self.expression(0)?);
                ExprKind::LetPattern {
                    pattern,
                    value,
                    body,
                }
            } else {
                let bindings = self.binding()?;
                self.expect(&TokenKind::In, "in after local binding")?;
                let body = Box::new(self.expression(0)?);
                ExprKind::Let { bindings, body }
            }
        } else if self.eat(&TokenKind::If) {
            let condition = Box::new(self.expression(0)?);
            self.expect(&TokenKind::Then, "then")?;
            let then_branch = Box::new(self.expression(0)?);
            self.expect(&TokenKind::Else, "else")?;
            let else_branch = Box::new(self.expression(0)?);
            ExprKind::If {
                condition,
                then_branch,
                else_branch,
            }
        } else if self.eat(&TokenKind::Fun) {
            let once = matches!(self.peek(), Some(TokenKind::Identifier(name)) if name == "once")
                && self
                    .tokens
                    .get(self.cursor + 1)
                    .is_some_and(|token| token.kind != TokenKind::Arrow);
            if once {
                self.bump()?;
            }
            let mut parameters = vec![self.parameter()?];
            while self.peek() != Some(&TokenKind::Arrow) {
                parameters.push(self.parameter()?);
            }
            self.expect(&TokenKind::Arrow, "-> after function parameters")?;
            ExprKind::Function {
                once,
                parameters,
                body: Box::new(self.expression(0)?),
            }
        } else if matches!(self.peek(), Some(TokenKind::Operator(op)) if ["-", "+", "&", "*"].contains(&op.as_str()))
        {
            let TokenKind::Operator(operator) = self.bump()?.kind else {
                unreachable!()
            };
            if operator == "-" && matches!(self.peek(), Some(TokenKind::Number(_))) {
                let TokenKind::Number(value) = self.bump()?.kind else {
                    unreachable!()
                };
                ExprKind::Number(value.negated())
            } else {
                let precedence = if operator == "&" || operator == "*" {
                    91
                } else {
                    80
                };
                ExprKind::Unary {
                    operator,
                    operand: Box::new(self.expression(precedence)?),
                }
            }
        } else {
            return self.atom();
        };
        Ok(Expr {
            kind,
            span: Span {
                start,
                end: self.previous_end(),
            },
        })
    }
    fn atom(&mut self) -> Result<Expr, ParseError> {
        if matches!(self.peek(), Some(TokenKind::Async | TokenKind::Await)) {
            let token = self.bump()?;
            self.expect(&TokenKind::LeftParen, "( after async or await")?;
            let body = Box::new(self.expression(0)?);
            self.expect(&TokenKind::RightParen, ") after async or await body")?;
            return Ok(Expr {
                kind: match token.kind {
                    TokenKind::Async => ExprKind::Async(body),
                    TokenKind::Await => ExprKind::Await(body),
                    _ => unreachable!(),
                },
                span: Span {
                    start: token.span.start,
                    end: self.previous_end(),
                },
            });
        }
        let mut value = self.atom_value()?;
        while self.eat(&TokenKind::Dot) {
            let name = self.identifier()?;
            value = Expr {
                span: Span {
                    start: value.span.start,
                    end: self.previous_end(),
                },
                kind: ExprKind::Field {
                    value: Box::new(value),
                    name,
                },
            };
        }
        Ok(value)
    }

    fn atom_value(&mut self) -> Result<Expr, ParseError> {
        let start = self.position().start;
        if self.eat(&TokenKind::Unsafe) {
            if self.peek() != Some(&TokenKind::LeftParen) {
                return Err(self.error("expected ( after unsafe"));
            }
            let body = self.atom_value()?;
            return Ok(Expr {
                span: Span {
                    start,
                    end: body.span.end,
                },
                kind: ExprKind::Unsafe(Box::new(body)),
            });
        }
        if self.eat(&TokenKind::LeftBrace) {
            // A field name followed by `with` starts a record update, not a
            // field list; punned fields may omit the `= value` part.
            let literal = self.peek() == Some(&TokenKind::RightBrace)
                || (matches!(self.peek(), Some(TokenKind::Identifier(_)))
                    && self.tokens.get(self.cursor + 1).is_some_and(|token| {
                        matches!(
                            token.kind,
                            TokenKind::Equal | TokenKind::Comma | TokenKind::RightBrace
                        )
                    }));
            let base = if literal {
                None
            } else {
                let base = self.expression(0)?;
                self.expect(&TokenKind::With, "with in record update")?;
                Some(Box::new(base))
            };
            let mut fields = Vec::new();
            while self.peek() != Some(&TokenKind::RightBrace) {
                let start = self.position().start;
                let name = self.identifier()?;
                let name_end = self.previous_end();
                // Field punning: a bare name takes its value from the in-scope
                // binding of the same name.
                let value = if self.eat(&TokenKind::Equal) {
                    self.expression(0)?
                } else {
                    Expr {
                        kind: ExprKind::Name(vec![name.clone()]),
                        span: Span {
                            start,
                            end: name_end,
                        },
                    }
                };
                fields.push(RecordField {
                    name,
                    value,
                    span: Span {
                        start,
                        end: self.previous_end(),
                    },
                });
                if !self.field_separator() {
                    break;
                }
            }
            self.expect(&TokenKind::RightBrace, "} after record expression")?;
            return Ok(Expr {
                kind: ExprKind::Record { base, fields },
                span: Span {
                    start,
                    end: self.previous_end(),
                },
            });
        }
        if matches!(self.peek(), Some(TokenKind::Identifier(_))) {
            let mut path = vec![self.identifier()?];
            while path
                .last()
                .is_some_and(|part| part.starts_with(char::is_uppercase))
                && self.eat(&TokenKind::Dot)
            {
                path.push(self.identifier()?);
            }
            return Ok(Expr {
                kind: ExprKind::Name(path),
                span: Span {
                    start,
                    end: self.previous_end(),
                },
            });
        }
        if self.eat(&TokenKind::LeftParen) {
            if self.eat(&TokenKind::RightParen) {
                return Ok(Expr {
                    kind: ExprKind::Unit,
                    span: Span {
                        start,
                        end: self.previous_end(),
                    },
                });
            }
            let mut expression = self.expression(0)?;
            if self.eat(&TokenKind::Comma) {
                let mut elements = vec![expression, self.expression(0)?];
                while self.eat(&TokenKind::Comma) {
                    elements.push(self.expression(0)?);
                }
                expression = Expr {
                    kind: ExprKind::Tuple(elements),
                    span: Span {
                        start,
                        end: self.previous_end(),
                    },
                };
            }
            if self.eat(&TokenKind::Colon) {
                let annotation = self.type_expression()?;
                let span = Span {
                    start,
                    end: annotation.span.end,
                };
                expression = Expr {
                    kind: ExprKind::Annotated {
                        expression: Box::new(expression),
                        annotation,
                    },
                    span,
                };
            }
            self.expect(&TokenKind::RightParen, ") after expression")?;
            expression.span = Span {
                start,
                end: self.previous_end(),
            };
            return Ok(expression);
        }
        let kind = match self.peek() {
            Some(TokenKind::Number(value)) => ExprKind::Number(value.clone()),
            Some(TokenKind::String(value)) => ExprKind::String(value.clone()),
            Some(TokenKind::Character(value)) => ExprKind::Character(*value),
            Some(TokenKind::True) => ExprKind::Boolean(true),
            Some(TokenKind::False) => ExprKind::Boolean(false),
            _ => return Err(self.error("expected an expression")),
        };
        let span = self.bump()?.span;
        Ok(Expr { kind, span })
    }
}
