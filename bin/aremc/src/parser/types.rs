//! Type expression parsing: products, applications, and trait bounds.

use super::*;

impl Parser<'_> {
    pub(super) fn type_expression(&mut self) -> Result<Type, ParseError> {
        let argument = self.type_product()?;
        if self.eat(&TokenKind::Arrow) {
            let result = self.type_expression()?;
            let span = Span {
                start: argument.span.start,
                end: result.span.end,
            };
            Ok(Type {
                kind: TypeKind::Function {
                    argument: Box::new(argument),
                    result: Box::new(result),
                },
                span,
            })
        } else {
            Ok(argument)
        }
    }

    pub(super) fn type_atom(&mut self) -> Result<Type, ParseError> {
        let start = self.position().start;
        if self.eat(&TokenKind::Operator("&".into())) {
            let lifetime = if let Some(TokenKind::TypeVariable(name)) = self.peek()
                && self
                    .tokens
                    .get(self.cursor + 1)
                    .is_some_and(|token| match &token.kind {
                        TokenKind::Identifier(_)
                        | TokenKind::TypeVariable(_)
                        | TokenKind::LeftParen => true,
                        TokenKind::Operator(operator) => operator == "&",
                        _ => false,
                    }) {
                let name = name.clone();
                self.bump()?;
                Some(name)
            } else {
                None
            };
            let inner = self.type_atom()?;
            return Ok(Type {
                span: Span {
                    start,
                    end: inner.span.end,
                },
                kind: TypeKind::Borrowed {
                    lifetime,
                    inner: Box::new(inner),
                },
            });
        }
        if self.eat(&TokenKind::LeftParen) {
            let mut ty = self.type_expression()?;
            self.expect(&TokenKind::RightParen, ") after type")?;
            ty.span = Span {
                start,
                end: self.previous_end(),
            };
            return Ok(ty);
        }
        if let Some(TokenKind::TypeVariable(name)) = self.peek() {
            let name = name.clone();
            let span = self.bump()?.span;
            return Ok(Type {
                kind: TypeKind::Variable(name),
                span,
            });
        }
        let path = self.path()?;
        let arguments = self.type_arguments()?;
        Ok(Type {
            kind: TypeKind::Named { path, arguments },
            span: Span {
                start,
                end: self.previous_end(),
            },
        })
    }

    pub(super) fn type_product(&mut self) -> Result<Type, ParseError> {
        let first = self.type_atom()?;
        if !self.eat(&TokenKind::Operator("*".into())) {
            return Ok(first);
        }
        let start = first.span.start;
        let mut elements = vec![first, self.type_atom()?];
        while self.eat(&TokenKind::Operator("*".into())) {
            elements.push(self.type_atom()?);
        }
        Ok(Type {
            span: Span {
                start,
                end: self.previous_end(),
            },
            kind: TypeKind::Product(elements),
        })
    }

    pub(super) fn type_arguments(&mut self) -> Result<Vec<Type>, ParseError> {
        let mut arguments = Vec::new();
        if self.eat(&TokenKind::Operator("<".into())) {
            arguments.push(self.type_expression()?);
            while self.eat(&TokenKind::Comma) {
                arguments.push(self.type_expression()?);
            }
            self.close_type_arguments()?;
        }
        Ok(arguments)
    }

    pub(super) fn trait_bound(&mut self) -> Result<TraitBound, ParseError> {
        let start = self.position().start;
        let path = self.path()?;
        let mut arguments = Vec::new();
        let mut associated = Vec::new();
        if self.eat(&TokenKind::Operator("<".into())) {
            loop {
                if let (Some(TokenKind::Identifier(name)), Some(TokenKind::Equal)) = (
                    self.peek(),
                    self.tokens.get(self.cursor + 1).map(|token| &token.kind),
                ) {
                    let name = name.clone();
                    self.bump()?;
                    self.bump()?;
                    associated.push((name, self.type_expression()?));
                } else {
                    if !associated.is_empty() {
                        return Err(self.error(
                            "positional trait arguments must precede associated type equalities",
                        ));
                    }
                    arguments.push(self.type_expression()?);
                }
                if !self.eat(&TokenKind::Comma) {
                    break;
                }
            }
            self.close_type_arguments()?;
        }
        Ok(TraitBound {
            path,
            arguments,
            associated,
            span: Span {
                start,
                end: self.previous_end(),
            },
        })
    }

    pub(super) fn close_type_arguments(&mut self) -> Result<(), ParseError> {
        // The lexer uses maximal munch: nested IO<IO<Unit>> ends in a >> token.
        // Split only in type context, preserving byte spans and expression operators.
        if let Some(Token {
            kind: TokenKind::Operator(op),
            span,
        }) = self.tokens.get(self.cursor)
            && let Some(remaining) = op.strip_prefix('>')
        {
            let first = Token {
                kind: TokenKind::Operator(">".into()),
                span: Span {
                    start: span.start,
                    end: span.start + 1,
                },
            };
            if !remaining.is_empty() {
                let kind = if remaining == "=" {
                    TokenKind::Equal
                } else {
                    TokenKind::Operator(remaining.into())
                };
                let rest = Token {
                    kind,
                    span: Span {
                        start: span.start + 1,
                        end: span.end,
                    },
                };
                self.tokens[self.cursor] = first;
                self.tokens.insert(self.cursor + 1, rest);
            }
            self.cursor += 1;
            return Ok(());
        }
        Err(self.error("expected > after type arguments"))
    }
}
