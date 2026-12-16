//! Parser for the initial Arem subset; unsupported syntax is diagnosed, not skipped.

use std::fmt;

use crate::lexer::{LexError, Span, Token, TokenKind, lex};
use crate::syntax::{Binding, Expr, ExprKind, Item, Module, Parameter, Type, TypeKind};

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
    Parser {
        tokens: lex(source)?,
        cursor: 0,
        source_len: source.len(),
    }
    .module()
}

struct Parser {
    tokens: Vec<Token>,
    cursor: usize,
    source_len: usize,
}

impl Parser {
    fn peek(&self) -> Option<&TokenKind> {
        self.tokens.get(self.cursor).map(|token| &token.kind)
    }

    fn position(&self) -> Span {
        self.tokens.get(self.cursor).map_or(
            Span {
                start: self.source_len,
                end: self.source_len,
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

    fn module(mut self) -> Result<Module, ParseError> {
        let mut items = Vec::new();
        while self.peek().is_some() {
            if self.eat(&TokenKind::DoubleSemicolon) {
                continue;
            }
            if self.peek() == Some(&TokenKind::Let) {
                items.push(Item::Let(self.binding()?));
            } else if self.peek() == Some(&TokenKind::Open) {
                let start = self.bump()?.span.start;
                let rust = self.eat(&TokenKind::Rust);
                let path = self.path()?;
                items.push(Item::Open {
                    rust,
                    path,
                    span: Span {
                        start,
                        end: self.previous_end(),
                    },
                });
            } else {
                return Err(self.error("expected a let binding or open declaration"));
            }
        }
        Ok(Module { items })
    }

    fn binding(&mut self) -> Result<Binding, ParseError> {
        let start = self.position().start;
        self.expect(&TokenKind::Let, "let")?;
        let recursive = self.eat(&TokenKind::Rec);
        let name = self.identifier()?;
        let mut parameters = Vec::new();
        while matches!(
            self.peek(),
            Some(TokenKind::Identifier(_) | TokenKind::Underscore | TokenKind::LeftParen)
        ) {
            parameters.push(self.parameter()?);
        }
        let annotation = if self.eat(&TokenKind::Colon) {
            Some(self.type_expression()?)
        } else {
            None
        };
        self.expect(&TokenKind::Equal, "= after binding name and parameters")?;
        let value = Box::new(self.expression(0)?);
        let end = value.span.end;
        Ok(Binding {
            name,
            recursive,
            parameters,
            annotation,
            value,
            span: Span { start, end },
        })
    }

    fn parameter(&mut self) -> Result<Parameter, ParseError> {
        let start = self.position().start;
        let parenthesized = self.eat(&TokenKind::LeftParen);
        let name = if self.eat(&TokenKind::Underscore) {
            "_".into()
        } else {
            self.identifier()?
        };
        let annotation = if parenthesized && self.eat(&TokenKind::Colon) {
            Some(self.type_expression()?)
        } else {
            None
        };
        if parenthesized {
            self.expect(&TokenKind::RightParen, ") after parameter")?;
        }
        Ok(Parameter {
            name,
            annotation,
            span: Span {
                start,
                end: self.previous_end(),
            },
        })
    }

    fn type_expression(&mut self) -> Result<Type, ParseError> {
        let argument = self.type_atom()?;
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

    fn type_atom(&mut self) -> Result<Type, ParseError> {
        let start = self.position().start;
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
        let mut arguments = Vec::new();
        if self.eat(&TokenKind::Operator("<".into())) {
            arguments.push(self.type_expression()?);
            while self.eat(&TokenKind::Comma) {
                arguments.push(self.type_expression()?);
            }
            self.close_type_arguments()?;
        }
        Ok(Type {
            kind: TypeKind::Named { path, arguments },
            span: Span {
                start,
                end: self.previous_end(),
            },
        })
    }

    fn close_type_arguments(&mut self) -> Result<(), ParseError> {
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

    fn expression(&mut self, minimum: u8) -> Result<Expr, ParseError> {
        let mut left = self.prefix()?;
        loop {
            // Function application binds more tightly than infix operators.
            if minimum <= 90 && self.starts_atom() {
                let argument = self.atom()?;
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

    fn starts_atom(&self) -> bool {
        matches!(
            self.peek(),
            Some(
                TokenKind::Identifier(_)
                    | TokenKind::Integer(_)
                    | TokenKind::String(_)
                    | TokenKind::Character(_)
                    | TokenKind::True
                    | TokenKind::False
                    | TokenKind::LeftParen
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
        let kind = if self.peek() == Some(&TokenKind::Let) {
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
            let mut parameters = vec![self.parameter()?];
            while self.peek() != Some(&TokenKind::Arrow) {
                parameters.push(self.parameter()?);
            }
            self.expect(&TokenKind::Arrow, "-> after function parameters")?;
            ExprKind::Function {
                parameters,
                body: Box::new(self.expression(0)?),
            }
        } else if matches!(self.peek(), Some(TokenKind::Operator(op)) if op == "-" || op == "+") {
            let TokenKind::Operator(operator) = self.bump()?.kind else {
                unreachable!()
            };
            ExprKind::Unary {
                operator,
                operand: Box::new(self.expression(80)?),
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
        let start = self.position().start;
        if matches!(self.peek(), Some(TokenKind::Identifier(_))) {
            let path = self.path()?;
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
            Some(TokenKind::Integer(value)) => ExprKind::Integer(*value),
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

#[cfg(test)]
mod tests {
    use super::*;

    fn binding(source: &str) -> Binding {
        let mut module = parse(source).unwrap();
        assert_eq!(module.items.len(), 1);
        let Item::Let(binding) = module.items.remove(0) else {
            panic!("expected binding")
        };
        binding
    }

    #[test]
    fn approved_entry_point_and_snake_case_escape_hatch() {
        let main = binding("let main : IO<Unit> = unsafe_perform_io action");
        assert_eq!(main.name, "main");
        assert!(main.parameters.is_empty());
        let TypeKind::Named { path, arguments } = main.annotation.unwrap().kind else {
            panic!()
        };
        assert_eq!(path, ["IO"]);
        assert!(
            matches!(&arguments[0].kind, TypeKind::Named { path, arguments } if path == &["Unit"] && arguments.is_empty())
        );
        let ExprKind::Apply { function, .. } = main.value.kind else {
            panic!()
        };
        assert_eq!(
            function.kind,
            ExprKind::Name(vec!["unsafe_perform_io".into()])
        );
    }

    #[test]
    fn imports_and_multiple_bindings_without_terminators() {
        let module =
            parse("open Module.Sub\nopen rust Rayon.Prelude\nlet x = 1\nlet y = x").unwrap();
        assert_eq!(module.items.len(), 4);
        assert!(
            matches!(&module.items[0], Item::Open { rust: false, path, .. } if path == &["Module", "Sub"])
        );
        assert!(
            matches!(&module.items[1], Item::Open { rust: true, path, .. } if path == &["Rayon", "Prelude"])
        );
    }

    #[test]
    fn typed_positional_parameters_and_return_annotation() {
        let add = binding("let add (x : Number) y : Number = x + y");
        assert_eq!(add.parameters.len(), 2);
        assert!(add.parameters[0].annotation.is_some());
        assert!(add.parameters[1].annotation.is_none());
        assert!(add.annotation.is_some());
    }

    #[test]
    fn nested_generic_closers_and_adjacent_binding_equals() {
        for source in [
            "let x : IO<IO<Unit>> = action",
            "let x : IO<IO<Unit>>=action",
        ] {
            let x = binding(source);
            let ty = x.annotation.unwrap();
            assert_eq!(ty.span.start, 8);
            assert_eq!(ty.span.end, 20);
            let TypeKind::Named { arguments, .. } = ty.kind else {
                panic!()
            };
            assert!(
                matches!(&arguments[0].kind, TypeKind::Named { path, arguments } if path == &["IO"] && arguments.len() == 1)
            );
        }
    }

    #[test]
    fn generic_arguments_and_right_associative_function_types() {
        let x = binding("let x : Result<'a, Error> -> 'b -> IO<Unit> = f");
        let TypeKind::Function { argument, result } = x.annotation.unwrap().kind else {
            panic!()
        };
        assert!(matches!(argument.kind, TypeKind::Named { arguments, .. } if arguments.len() == 2));
        assert!(matches!(result.kind, TypeKind::Function { .. }));
    }

    #[test]
    fn parenthesized_function_type() {
        let x = binding("let x : (Number -> Number) -> Number = f");
        let TypeKind::Function { argument, .. } = x.annotation.unwrap().kind else {
            panic!()
        };
        assert!(matches!(argument.kind, TypeKind::Function { .. }));
    }

    #[test]
    fn arithmetic_precedence_and_left_associativity() {
        let x = binding("let x = 10 - 2 - 3 * 4");
        let ExprKind::Binary {
            operator,
            left,
            right,
        } = x.value.kind
        else {
            panic!()
        };
        assert_eq!(operator, "-");
        assert!(matches!(left.kind, ExprKind::Binary { operator, .. } if operator == "-"));
        assert!(matches!(right.kind, ExprKind::Binary { operator, .. } if operator == "*"));
    }

    #[test]
    fn application_is_curried_and_binds_tightly() {
        let x = binding("let x = add 1 2 + 3");
        let ExprKind::Binary { left, .. } = x.value.kind else {
            panic!()
        };
        let ExprKind::Apply { function, argument } = left.kind else {
            panic!()
        };
        assert_eq!(argument.kind, ExprKind::Integer(2));
        assert!(matches!(function.kind, ExprKind::Apply { .. }));
    }

    #[test]
    fn local_bindings_functions_and_conditionals() {
        let x = binding("let rec f x = let y = x in if true then (fun z -> z) y else f x");
        assert!(x.recursive);
        let ExprKind::Let { body, .. } = x.value.kind else {
            panic!()
        };
        assert!(matches!(body.kind, ExprKind::If { .. }));
    }

    #[test]
    fn expression_annotations_and_unit() {
        let x = binding("let x = (action : IO<Unit>)");
        assert!(matches!(x.value.kind, ExprKind::Annotated { .. }));
        assert_eq!(binding("let x = ()").value.kind, ExprKind::Unit);
    }

    #[test]
    fn unary_minus_and_grouping() {
        let x = binding("let x = -(1 + 2)");
        let ExprKind::Unary { operand, .. } = x.value.kind else {
            panic!()
        };
        assert!(matches!(operand.kind, ExprKind::Binary { .. }));
    }

    #[test]
    fn generic_parsing_does_not_split_expression_comparisons() {
        let x = binding("let x : IO<Unit>= wrap (a >= b)");
        let ExprKind::Apply { argument, .. } = x.value.kind else {
            panic!()
        };
        assert!(matches!(argument.kind, ExprKind::Binary { operator, .. } if operator == ">="));
    }

    #[test]
    fn comparison_and_boolean_precedence() {
        let x = binding("let x = a + b > c && false || true");
        let ExprKind::Binary { operator, left, .. } = x.value.kind else {
            panic!()
        };
        assert_eq!(operator, "||");
        let ExprKind::Binary { operator, left, .. } = left.kind else {
            panic!()
        };
        assert_eq!(operator, "&&");
        let ExprKind::Binary { operator, left, .. } = left.kind else {
            panic!()
        };
        assert_eq!(operator, ">");
        assert!(matches!(left.kind, ExprKind::Binary { operator, .. } if operator == "+"));
    }

    #[test]
    fn qualified_type_and_value_paths() {
        let x = binding("let x : Module.Sub.Value = Module.Sub.value");
        assert!(
            matches!(x.annotation.unwrap().kind, TypeKind::Named { path, .. } if path == ["Module", "Sub", "Value"])
        );
        assert_eq!(
            x.value.kind,
            ExprKind::Name(vec!["Module".into(), "Sub".into(), "value".into()])
        );
    }

    #[test]
    fn missing_expression_reports_eof() {
        let error = parse("let x =").unwrap_err();
        assert_eq!(error.span, Span { start: 7, end: 7 });
        assert!(error.message.contains("expression"));
    }

    #[test]
    fn malformed_and_unsupported_syntax_is_not_ignored() {
        for source in [
            "let = 1",
            "let x : IO<> = f",
            "let x : IO<Unit = f",
            "open Module.",
            "let x = (1",
            "let x = if true then 1",
            "let x = let y = 1",
            "let x = fun -> 1",
            "let x = fun y",
            "let x = 1 @ 2",
            "let f ~x = x",
            "let f ?x = x",
            "type t = T",
        ] {
            assert!(parse(source).is_err(), "accepted {source:?}");
        }
    }

    #[test]
    fn byte_spans_include_grouping_and_unicode_literals() {
        let x = binding("let x = (\"λ\")");
        assert_eq!(x.span, Span { start: 0, end: 14 });
        assert_eq!(x.value.span, Span { start: 8, end: 14 });
    }

    #[test]
    fn empty_modules_and_double_semicolon_separators() {
        assert!(parse("(* empty *)").unwrap().items.is_empty());
        assert_eq!(parse(";; let x = 1;; let y = 2;;").unwrap().items.len(), 2);
    }
}
