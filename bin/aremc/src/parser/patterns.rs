//! Pattern parsing: alternatives and pattern atoms.

use super::*;

impl Parser<'_> {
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

    /// A pattern without alternatives: a payload pattern plus an optional `as` alias.
    pub(super) fn pattern_single(&mut self) -> Result<Pattern, ParseError> {
        let pattern = self.pattern()?;
        if self.peek() != Some(&TokenKind::As) {
            return Ok(pattern);
        }
        let name = match &pattern.kind {
            PatternKind::Binding(parameter) if parameter.name != "_" => parameter.name.clone(),
            _ => {
                return Err(self.error("`as` requires a binding name on the left"));
            }
        };
        let start = pattern.span.start;
        self.bump()?;
        let inner = self.pattern_single()?;
        let end = inner.span.end;
        Ok(Pattern {
            kind: PatternKind::Alias {
                name,
                pattern: Box::new(inner),
            },
            span: Span { start, end },
        })
    }

    /// A match-arm pattern: `as` aliases joined by `|` alternatives.
    pub(super) fn pattern_top(&mut self) -> Result<Pattern, ParseError> {
        let first = self.pattern_single()?;
        if self.peek() != Some(&TokenKind::Pipe) || !self.next_starts_pattern_atom() {
            return Ok(first);
        }
        let start = first.span.start;
        let mut alternatives = vec![first];
        while self.eat(&TokenKind::Pipe) {
            alternatives.push(self.pattern_single()?);
        }
        Ok(Pattern {
            kind: PatternKind::Alternatives(alternatives),
            span: Span {
                start,
                end: self.previous_end(),
            },
        })
    }

    /// After `let`, the left-hand side is a destructuring pattern (instead of
    /// a plain binding) when it begins with a non-name pattern atom — `(`,
    /// `{`, `_`, a literal — or when it contains an `as` alias or a top-level
    /// `|` alternative before the `=`. A name without either keeps the
    /// generalized binding path, so existing local function bindings such as
    /// `let f (x : I32) = x in body` are unaffected.
    pub(super) fn let_lhs_is_pattern(&self) -> bool {
        let tokens = &self.tokens[self.cursor + 1..];
        let Some(first) = tokens.first() else {
            return false;
        };
        if matches!(first.kind, TokenKind::Async | TokenKind::Rec) {
            return false;
        }
        if matches!(
            first.kind,
            TokenKind::Underscore
                | TokenKind::Number(_)
                | TokenKind::String(_)
                | TokenKind::Character(_)
                | TokenKind::True
                | TokenKind::False
                | TokenKind::LeftParen
                | TokenKind::LeftBrace
        ) || matches!(&first.kind, TokenKind::Operator(op) if op == "-")
        {
            return true;
        }
        let mut depth = 0usize;
        for token in &tokens[1..] {
            match &token.kind {
                TokenKind::LeftParen | TokenKind::LeftBrace => depth += 1,
                TokenKind::RightParen | TokenKind::RightBrace => {
                    depth = depth.saturating_sub(1);
                }
                kind if depth == 0 => {
                    if matches!(kind, TokenKind::As | TokenKind::Pipe) {
                        return true;
                    }
                    if matches!(kind, TokenKind::Equal) {
                        return false;
                    }
                }
                _ => (),
            }
        }
        false
    }

    pub(super) fn starts_pattern_atom(&self) -> bool {
        self.peek()
            .is_some_and(|kind| self.token_starts_pattern_atom(kind))
    }

    /// Lookahead past `|`: alternatives only begin when a pattern atom follows,
    /// so a stray separator surfaces as the usual `->` diagnostic.
    pub(super) fn next_starts_pattern_atom(&self) -> bool {
        self.tokens
            .get(self.cursor + 1)
            .is_some_and(|token| self.token_starts_pattern_atom(&token.kind))
    }

    fn token_starts_pattern_atom(&self, kind: &TokenKind) -> bool {
        matches!(
            kind,
            TokenKind::Identifier(_)
                | TokenKind::Underscore
                | TokenKind::Number(_)
                | TokenKind::String(_)
                | TokenKind::Character(_)
                | TokenKind::True
                | TokenKind::False
                | TokenKind::LeftParen
                | TokenKind::LeftBrace
        ) || matches!(kind, TokenKind::Operator(op) if op == "-")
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
                // A single pattern: aliases are allowed, alternatives are not.
                let mut pattern = self.pattern_single()?;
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
