//! Expression parsing: operators, prefixes, and atomic expressions.

use super::*;

impl Parser {

    pub(super) fn expression(&mut self, minimum: u8) -> Result<Expr, ParseError> {
        let mut left = self.prefix()?;
        loop {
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

    pub(super) fn starts_atom(&self) -> bool {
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
            )
        )
    }

    pub(super) fn infix(&self) -> Option<(String, u8, bool)> {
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

    pub(super) fn prefix(&mut self) -> Result<Expr, ParseError> {
        let start = self.position().start;
        let kind = if self.eat(&TokenKind::LetBind) {
            let parameter = self.parameter()?;
            self.expect(&TokenKind::Equal, "= after let* parameter")?;
            let action = Box::new(self.expression(0)?);
            self.expect(&TokenKind::In, "in after let* action")?;
            let body = Box::new(self.expression(0)?);
            ExprKind::LetBind {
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
                let pattern = self.pattern()?;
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
            let binding = self.binding()?;
            self.expect(&TokenKind::In, "in after local binding")?;
            let body = Box::new(self.expression(0)?);
            ExprKind::Let { binding, body }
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

    pub(super) fn atom(&mut self) -> Result<Expr, ParseError> {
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

    pub(super) fn atom_value(&mut self) -> Result<Expr, ParseError> {
        let start = self.position().start;
        if self.eat(&TokenKind::LeftBrace) {
            let literal = self.peek() == Some(&TokenKind::RightBrace)
                || (matches!(self.peek(), Some(TokenKind::Identifier(_)))
                    && self
                        .tokens
                        .get(self.cursor + 1)
                        .is_some_and(|token| token.kind == TokenKind::Equal));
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
                self.expect(&TokenKind::Equal, "= after record field")?;
                let value = self.expression(0)?;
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


}
