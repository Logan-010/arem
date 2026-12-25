//! Pattern parsing: alternatives and pattern atoms.

use super::*;

impl Parser {
    pub(super) fn pattern(&mut self) -> Result<Pattern, ParseError> {
        let mut pattern = self.pattern_atom()?;
        if self.starts_pattern_atom() {
            let path = match &pattern.kind {
                PatternKind::Constructor {
                    path,
                    payload: None,
                } => path.clone(),
                PatternKind::Binding(parameter) if parameter.name != "_" => {
                    vec![parameter.name.clone()]
                }
                _ => return Err(self.error("only a constructor can take a pattern payload")),
            };
            let payload = self.pattern_atom()?;
            pattern.span.end = payload.span.end;
            pattern.kind = PatternKind::Constructor {
                path,
                payload: Some(Box::new(payload)),
            };
        }
        Ok(pattern)
    }

    pub(super) fn starts_pattern_atom(&self) -> bool {
        matches!(
            self.peek(),
            Some(
                TokenKind::Identifier(_)
                    | TokenKind::Underscore
                    | TokenKind::Number(_)
                    | TokenKind::String(_)
                    | TokenKind::Character(_)
                    | TokenKind::True
                    | TokenKind::False
                    | TokenKind::LeftParen
                    | TokenKind::LeftBrace
            )
        ) || matches!(self.peek(), Some(TokenKind::Operator(op)) if op == "-")
    }

    pub(super) fn pattern_atom(&mut self) -> Result<Pattern, ParseError> {
        let start = self.position().start;
        let kind = if self.eat(&TokenKind::LeftBrace) {
            let mut fields = Vec::new();
            while self.peek() != Some(&TokenKind::RightBrace) {
                let start = self.position().start;
                let name = self.identifier()?;
                self.expect(&TokenKind::Equal, "= after record pattern field")?;
                let value = self.pattern()?;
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
            self.expect(&TokenKind::RightBrace, "} after record pattern")?;
            PatternKind::Record(fields)
        } else if self.eat(&TokenKind::LeftParen) {
            if self.eat(&TokenKind::RightParen) {
                PatternKind::Literal(PatternLiteral::Unit)
            } else {
                let mut pattern = self.pattern()?;
                if self.eat(&TokenKind::Comma) {
                    let mut elements = vec![pattern, self.pattern()?];
                    while self.eat(&TokenKind::Comma) {
                        elements.push(self.pattern()?);
                    }
                    pattern = Pattern {
                        kind: PatternKind::Tuple(elements),
                        span: Span {
                            start,
                            end: self.previous_end(),
                        },
                    };
                }
                if self.eat(&TokenKind::Colon) {
                    let annotation = self.type_expression()?;
                    pattern = Pattern {
                        span: Span {
                            start,
                            end: annotation.span.end,
                        },
                        kind: PatternKind::Annotated {
                            pattern: Box::new(pattern),
                            annotation,
                        },
                    };
                }
                self.expect(&TokenKind::RightParen, ") after pattern")?;
                pattern.span = Span {
                    start,
                    end: self.previous_end(),
                };
                return Ok(pattern);
            }
        } else if self.eat(&TokenKind::Underscore) {
            PatternKind::Binding(Parameter {
                name: "_".into(),
                annotation: None,
                span: Span {
                    start,
                    end: self.previous_end(),
                },
            })
        } else if matches!(self.peek(), Some(TokenKind::Identifier(_))) {
            let path = self.path()?;
            if path.len() == 1
                && (path[0].starts_with(char::is_lowercase) || path[0].starts_with('_'))
            {
                PatternKind::Binding(Parameter {
                    name: path[0].clone(),
                    annotation: None,
                    span: Span {
                        start,
                        end: self.previous_end(),
                    },
                })
            } else {
                PatternKind::Constructor {
                    path,
                    payload: None,
                }
            }
        } else if self.eat(&TokenKind::Operator("-".into())) {
            let token = self.bump()?;
            let TokenKind::Number(value) = token.kind else {
                return Err(ParseError {
                    span: token.span,
                    message: "expected a number after - in pattern".into(),
                });
            };
            PatternKind::Literal(PatternLiteral::Number(value.negated()))
        } else {
            let token = self.bump()?;
            PatternKind::Literal(match token.kind {
                TokenKind::Number(value) => PatternLiteral::Number(value),
                TokenKind::String(value) => PatternLiteral::String(value),
                TokenKind::Character(value) => PatternLiteral::Character(value),
                TokenKind::True => PatternLiteral::Boolean(true),
                TokenKind::False => PatternLiteral::Boolean(false),
                _ => {
                    return Err(ParseError {
                        span: token.span,
                        message: "expected a pattern".into(),
                    });
                }
            })
        };
        Ok(Pattern {
            kind,
            span: Span {
                start,
                end: self.previous_end(),
            },
        })
    }
}
