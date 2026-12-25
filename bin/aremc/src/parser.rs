//! Parser for the initial Arem subset; unsupported syntax is diagnosed, not skipped.

use std::fmt;

use crate::lexer::{LexError, Span, Token, TokenKind, lex};
use crate::syntax::{
    AssociatedTypeBinding, AssociatedTypeDeclaration, Binding, ConstructorDeclaration, Expr,
    ExprKind, FieldDeclaration, ForeignDeclaration, GenericParameter, Implementation,
    ImportSelector, Item, MatchArm, Module, Parameter, Pattern, PatternKind, PatternLiteral,
    RecordField, TraitBound, TraitDeclaration, Type, TypeDeclaration, TypeKind,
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
            let item_start = self.position().start;
            let public = self.eat(&TokenKind::Pub);
            let pure_foreign = matches!(self.peek(), Some(TokenKind::Identifier(name)) if name == "pure")
                && self
                    .tokens
                    .get(self.cursor + 1)
                    .is_some_and(|token| token.kind == TokenKind::Foreign);
            let pure_trait = pure_foreign
                && self
                    .tokens
                    .get(self.cursor + 2)
                    .is_some_and(|token| token.kind == TokenKind::Trait);
            if pure_foreign {
                self.bump()?;
            }
            if pure_trait {
                self.bump()?;
            }
            let foreign_impl = self.peek() == Some(&TokenKind::Foreign)
                && self
                    .tokens
                    .get(self.cursor + 1)
                    .is_some_and(|token| token.kind == TokenKind::Impl);
            if foreign_impl {
                if pure_foreign {
                    return Err(
                        self.error("declare purity on a foreign trait, not its implementation")
                    );
                }
                if public {
                    return Err(self.error("implementations do not take pub"));
                }
                self.bump()?;
            }
            if public
                && !matches!(
                    self.peek(),
                    Some(
                        TokenKind::Let
                            | TokenKind::Type
                            | TokenKind::Opaque
                            | TokenKind::Foreign
                            | TokenKind::Trait
                    )
                )
            {
                return Err(self.error(
                    "pub applies only to module-level let, type, trait, or foreign declarations",
                ));
            }
            if self.peek() == Some(&TokenKind::Let) {
                let mut binding = self.binding()?;
                binding.public = public;
                binding.span.start = item_start;
                items.push(Item::Let(binding));
            } else if matches!(self.peek(), Some(TokenKind::Type | TokenKind::Opaque)) {
                let mut declaration = self.type_declaration(false)?;
                declaration.public = public;
                declaration.span.start = item_start;
                items.push(Item::Type(declaration));
            } else if self.peek() == Some(&TokenKind::Foreign) {
                self.bump()?;
                let start = item_start;
                if self.peek() == Some(&TokenKind::Type) {
                    if pure_foreign {
                        return Err(self.error("foreign types do not take a purity declaration"));
                    }
                    let mut declaration = self.type_declaration(true)?;
                    declaration.public = public;
                    declaration.span.start = start;
                    items.push(Item::Type(declaration));
                } else {
                    if self.peek() == Some(&TokenKind::Trait) {
                        return Err(self.error("Rust trait declarations require an explicit pure foreign trait promise"));
                    }
                    let name = self.identifier()?;
                    self.expect(&TokenKind::Colon, ": after foreign name")?;
                    let signature = self.type_expression()?;
                    self.expect(&TokenKind::Equal, "= before Rust path")?;
                    self.expect(&TokenKind::Rust, "rust")?;
                    let rust = self.string_literal()?;
                    items.push(Item::Foreign(ForeignDeclaration {
                        public,
                        pure: pure_foreign,
                        name,
                        signature,
                        rust,
                        span: Span {
                            start,
                            end: self.previous_end(),
                        },
                    }));
                }
            } else if self.peek() == Some(&TokenKind::Trait) {
                self.bump()?;
                let start = item_start;
                let name = self.identifier()?;
                let parameters = self.type_parameters()?;
                let rust = if pure_trait {
                    self.expect(&TokenKind::Equal, "= before Rust trait path")?;
                    self.expect(&TokenKind::Rust, "rust")?;
                    Some(self.string_literal()?)
                } else {
                    None
                };
                self.expect(&TokenKind::LeftBrace, "{ after trait name")?;
                let mut associated = Vec::new();
                let mut methods = Vec::new();
                let mut method_rust = Vec::new();
                while !self.eat(&TokenKind::RightBrace) {
                    if self.peek() == Some(&TokenKind::Type) {
                        let start = self.bump()?.span.start;
                        let name = self.identifier()?;
                        let parameters = self.type_parameters()?;
                        associated.push(AssociatedTypeDeclaration {
                            name,
                            parameters,
                            span: Span {
                                start,
                                end: self.previous_end(),
                            },
                        });
                    } else {
                        self.expect(&TokenKind::Let, "associated type or let method signature")?;
                        let name = self.identifier()?;
                        self.expect(&TokenKind::Colon, ": after method name")?;
                        methods.push((name.clone(), self.type_expression()?));
                        if self.eat(&TokenKind::Equal) {
                            if !pure_trait {
                                return Err(
                                    self.error("Rust method mappings require pure foreign trait")
                                );
                            }
                            self.expect(&TokenKind::Rust, "rust before method rename")?;
                            method_rust.push((name, self.string_literal()?));
                        }
                    }
                    self.eat(&TokenKind::Semicolon);
                }
                items.push(Item::Trait(TraitDeclaration {
                    public,
                    name,
                    parameters,
                    rust,
                    method_rust,
                    associated,
                    methods,
                    span: Span {
                        start,
                        end: self.previous_end(),
                    },
                }));
            } else if self.peek() == Some(&TokenKind::Impl) {
                self.bump()?;
                let start = item_start;
                let impl_parameters = self.type_parameters()?;
                let trait_path = self.path()?;
                let trait_arguments = self.type_arguments()?;
                self.expect(&TokenKind::For, "for")?;
                let target = self.type_expression()?;
                self.expect(&TokenKind::LeftBrace, "{ after implementation target")?;
                let mut associated = Vec::new();
                let mut methods = Vec::new();
                while !self.eat(&TokenKind::RightBrace) {
                    if self.peek() == Some(&TokenKind::Type) {
                        let start = self.bump()?.span.start;
                        let name = self.identifier()?;
                        let parameters = self.type_parameters()?;
                        self.expect(&TokenKind::Equal, "= after associated type")?;
                        let value = self.type_expression()?;
                        associated.push(AssociatedTypeBinding {
                            name,
                            parameters,
                            value,
                            span: Span {
                                start,
                                end: self.previous_end(),
                            },
                        });
                    } else {
                        methods.push(self.binding()?);
                    }
                    self.eat(&TokenKind::Semicolon);
                }
                items.push(Item::Impl(Implementation {
                    foreign: foreign_impl,
                    parameters: impl_parameters,
                    trait_path,
                    trait_arguments,
                    target,
                    associated,
                    methods,
                    span: Span {
                        start,
                        end: self.previous_end(),
                    },
                }));
            } else if self.eat(&TokenKind::Unopen) {
                let path = self.path()?;
                let selectors = self.import_selectors()?;
                items.push(Item::Unopen {
                    path,
                    selectors,
                    span: Span {
                        start: item_start,
                        end: self.previous_end(),
                    },
                });
            } else if self.peek() == Some(&TokenKind::Open) {
                let start = self.bump()?.span.start;
                let public = self.eat(&TokenKind::Public);
                let rust = self.eat(&TokenKind::Rust);
                let path = self.path()?;
                let selectors = self.import_selectors()?;
                items.push(Item::Open {
                    public,
                    rust,
                    path,
                    selectors,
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

    fn import_selectors(&mut self) -> Result<Option<Vec<ImportSelector>>, ParseError> {
        if !self.eat(&TokenKind::LeftParen) {
            return Ok(None);
        }
        let mut selectors = Vec::new();
        loop {
            let name = self.identifier()?;
            let constructors = if self.eat(&TokenKind::LeftParen) {
                let mut names = vec![self.identifier()?];
                while self.eat(&TokenKind::Comma) {
                    names.push(self.identifier()?);
                }
                self.expect(&TokenKind::RightParen, ") after constructors")?;
                Some(names)
            } else {
                None
            };
            selectors.push(ImportSelector { name, constructors });
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(&TokenKind::RightParen, ") after import selectors")?;
        Ok(Some(selectors))
    }

    fn string_literal(&mut self) -> Result<String, ParseError> {
        let token = self.bump()?;
        if let TokenKind::String(value) = token.kind {
            Ok(value)
        } else {
            Err(ParseError {
                span: token.span,
                message: "expected a quoted Rust path".into(),
            })
        }
    }

    fn type_parameters(&mut self) -> Result<Vec<String>, ParseError> {
        let mut parameters = Vec::new();
        if self.eat(&TokenKind::Operator("<".into())) {
            loop {
                let token = self.bump()?;
                let TokenKind::TypeVariable(name) = token.kind else {
                    return Err(self.error("expected a type variable"));
                };
                if parameters.contains(&name) {
                    return Err(self.error("duplicate type parameter"));
                }
                parameters.push(name);
                if !self.eat(&TokenKind::Comma) {
                    break;
                }
            }
            self.close_type_arguments()?;
        }
        Ok(parameters)
    }

    fn type_declaration(&mut self, foreign: bool) -> Result<TypeDeclaration, ParseError> {
        let start = self.position().start;
        let opaque = self.eat(&TokenKind::Opaque) || foreign;
        self.expect(&TokenKind::Type, "type")?;
        let name = self.identifier()?;
        let header = self.binding_type_parameters()?;
        if header.iter().any(|parameter| !parameter.bounds.is_empty()) {
            return Err(self.error("type declarations do not take trait bounds"));
        }
        let outlives = declared_outlives(&header)?;
        if foreign && !outlives.is_empty() {
            return Err(
                self.error("outlives bounds on foreign aliases must be declared on the Rust type")
            );
        }
        let (lifetimes, parameters): (Vec<_>, Vec<_>) =
            header.into_iter().partition(|parameter| parameter.lifetime);
        let lifetimes: Vec<_> = lifetimes
            .into_iter()
            .map(|parameter| parameter.name)
            .collect();
        let parameters = parameters
            .into_iter()
            .map(|parameter| parameter.name)
            .collect();
        self.expect(&TokenKind::Equal, "= after type name")?;
        let fields = if !foreign && self.eat(&TokenKind::LeftBrace) {
            let mut fields = Vec::new();
            while self.peek() != Some(&TokenKind::RightBrace) {
                let start = self.position().start;
                let public = self.eat(&TokenKind::Pub);
                let name = self.identifier()?;
                self.expect(&TokenKind::Colon, ": after record field")?;
                let ty = self.type_expression()?;
                let callable_lifetime = if self.eat(&TokenKind::Operator("+".into())) {
                    let token = self.bump()?;
                    let TokenKind::TypeVariable(name) = token.kind else {
                        return Err(ParseError {
                            span: token.span,
                            message: "expected a callable environment lifetime after +".into(),
                        });
                    };
                    Some(name)
                } else {
                    None
                };
                fields.push(FieldDeclaration {
                    public,
                    name,
                    ty,
                    callable_lifetime,
                    span: Span {
                        start,
                        end: self.previous_end(),
                    },
                });
                if !self.field_separator() {
                    break;
                }
            }
            self.expect(&TokenKind::RightBrace, "} after record fields")?;
            self.eat(&TokenKind::Semicolon);
            Some(fields)
        } else {
            None
        };
        let (constructors, rust) = if foreign {
            self.expect(&TokenKind::Rust, "rust")?;
            (Vec::new(), Some(self.string_literal()?))
        } else if fields.is_some() {
            (Vec::new(), None)
        } else {
            self.eat(&TokenKind::Pipe);
            let mut constructors = Vec::new();
            loop {
                let start = self.position().start;
                let name = self.identifier()?;
                let payload = if self.eat(&TokenKind::Of) {
                    Some(self.type_expression()?)
                } else {
                    None
                };
                constructors.push(ConstructorDeclaration {
                    name,
                    payload,
                    span: Span {
                        start,
                        end: self.previous_end(),
                    },
                });
                if !self.eat(&TokenKind::Pipe) {
                    break;
                }
            }
            (constructors, None)
        };
        Ok(TypeDeclaration {
            public: false,
            name,
            lifetimes,
            parameters,
            outlives,
            opaque,
            constructors,
            fields,
            rust,
            span: Span {
                start,
                end: self.previous_end(),
            },
        })
    }

    fn field_separator(&mut self) -> bool {
        self.eat(&TokenKind::Semicolon) || self.eat(&TokenKind::Comma)
    }

    fn binding_type_parameters(&mut self) -> Result<Vec<GenericParameter>, ParseError> {
        let mut parameters: Vec<GenericParameter> = Vec::new();
        if !self.eat(&TokenKind::Operator("<".into())) {
            return Ok(parameters);
        }
        loop {
            let start = self.position().start;
            let lifetime = self.eat(&TokenKind::Identifier("lifetime".into()));
            if lifetime && parameters.iter().any(|parameter| !parameter.lifetime) {
                return Err(self.error("lifetime parameters must precede type parameters"));
            }
            let token = self.bump()?;
            let TokenKind::TypeVariable(name) = token.kind else {
                return Err(ParseError {
                    span: token.span,
                    message: "expected a type variable in binding generic parameters".into(),
                });
            };
            if parameters.iter().any(|parameter| parameter.name == name) {
                return Err(ParseError {
                    span: token.span,
                    message: format!("duplicate type parameter `'{name}`"),
                });
            }
            let mut bounds: Vec<TraitBound> = Vec::new();
            let mut outlives = Vec::new();
            if self.eat(&TokenKind::Colon) {
                loop {
                    if lifetime || matches!(self.peek(), Some(TokenKind::TypeVariable(_))) {
                        let token = self.bump()?;
                        let TokenKind::TypeVariable(name) = token.kind else {
                            return Err(ParseError {
                                span: token.span,
                                message: "expected a lifetime in outlives bound".into(),
                            });
                        };
                        outlives.push((name, token.span));
                    } else {
                        let bound = self.trait_bound()?;
                        if bounds.iter().any(|previous| {
                            previous.path == bound.path
                                && previous.arguments.is_empty()
                                && previous.associated.is_empty()
                                && bound.arguments.is_empty()
                                && bound.associated.is_empty()
                        }) {
                            return Err(ParseError {
                                span: bound.span,
                                message: format!(
                                    "duplicate trait bound `{}`",
                                    bound.path.join(".")
                                ),
                            });
                        }
                        bounds.push(bound);
                    }
                    if !self.eat(&TokenKind::Operator("+".into())) {
                        break;
                    }
                }
            }
            parameters.push(GenericParameter {
                name,
                lifetime,
                bounds,
                outlives,
                span: Span {
                    start,
                    end: self.previous_end(),
                },
            });
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.close_type_arguments()?;
        Ok(parameters)
    }

    fn binding(&mut self) -> Result<Binding, ParseError> {
        let start = self.position().start;
        self.expect(&TokenKind::Let, "let")?;
        let recursive = self.eat(&TokenKind::Rec);
        let name = self.identifier()?;
        let type_parameters = self.binding_type_parameters()?;
        let outlives = declared_outlives(&type_parameters)?;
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
            public: false,
            name,
            recursive,
            type_parameters,
            outlives,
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

    fn type_atom(&mut self) -> Result<Type, ParseError> {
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

    fn type_product(&mut self) -> Result<Type, ParseError> {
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

    fn type_arguments(&mut self) -> Result<Vec<Type>, ParseError> {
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

    fn trait_bound(&mut self) -> Result<TraitBound, ParseError> {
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

    fn pattern(&mut self) -> Result<Pattern, ParseError> {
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

    fn starts_pattern_atom(&self) -> bool {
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

    fn pattern_atom(&mut self) -> Result<Pattern, ParseError> {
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

    fn atom(&mut self) -> Result<Expr, ParseError> {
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

fn declared_outlives(parameters: &[GenericParameter]) -> Result<Vec<(usize, usize)>, ParseError> {
    let mut bounds = Vec::new();
    for (index, parameter) in parameters.iter().enumerate() {
        for (name, span) in &parameter.outlives {
            let target = parameters
                .iter()
                .position(|parameter| parameter.lifetime && parameter.name == *name)
                .ok_or_else(|| ParseError {
                    span: *span,
                    message: format!("undeclared lifetime `'{name}` in outlives bound"),
                })?;
            if bounds.contains(&(index, target)) {
                return Err(ParseError {
                    span: *span,
                    message: format!("duplicate outlives bound `'{name}`"),
                });
            }
            bounds.push((index, target));
        }
    }
    Ok(bounds)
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
    fn let_bind_preserves_scopes_annotations_and_spans() {
        let source =
            "let program = let* (value : String) = action in let* _ = next value in finish";
        let program = binding(source);
        let ExprKind::LetBind {
            parameter,
            action,
            body,
        } = &program.value.kind
        else {
            panic!()
        };
        assert_eq!(parameter.name, "value");
        assert!(parameter.annotation.is_some());
        assert_eq!(&source[action.span.start..action.span.end], "action");
        assert!(matches!(&body.kind, ExprKind::LetBind { .. }));
        assert_eq!(
            &source[program.value.span.start..program.value.span.end],
            "let* (value : String) = action in let* _ = next value in finish"
        );
        for source in [
            "let program = let* x action in x",
            "let program = let* x = action",
            "let program = let* = action in x",
            "let program = let+ x = action in x",
            "let (let*) action continuation = action",
        ] {
            assert!(parse(source).is_err(), "{source}");
        }
    }

    #[test]
    fn let_bind_tokens_require_adjacency_and_preserve_comment_priority() {
        let tokens = lex("let* x = action -- comment\n in x").unwrap();
        assert_eq!(tokens[0].kind, TokenKind::LetBind);
        assert_eq!(tokens[0].span, Span { start: 0, end: 4 });
        assert_eq!(lex("let *").unwrap()[0].kind, TokenKind::Let);
        assert_eq!(lex("let-- comment").unwrap()[0].kind, TokenKind::Let);
        let tokens = lex("let*-- comment\nx").unwrap();
        assert_eq!(tokens[0].kind, TokenKind::LetBind);
        assert_eq!(tokens.len(), 2);
    }

    #[test]
    fn module_visibility_is_explicit_and_spans_include_pub() {
        let source = "pub let rec shown x = x\nlet private x = x\npub opaque type Box<'a> = Box of 'a\npub foreign type Error = rust \"std::io::Error\"\npub foreign output : String -> IO<Result<Unit, Error>> = rust \"__arem::write_line\"\npub trait Monad { type Action<'a>; let pure : 'a -> Action<'a> }";
        let module = parse(source).unwrap();
        let Item::Let(public) = &module.items[0] else {
            panic!()
        };
        let Item::Let(private) = &module.items[1] else {
            panic!()
        };
        assert!(public.public && public.recursive);
        assert!(!private.public);
        assert!(source[public.span.start..public.span.end].starts_with("pub let rec"));
        assert!(matches!(&module.items[2], Item::Type(value) if value.public && value.opaque));
        assert!(
            matches!(&module.items[3], Item::Type(value) if value.public && value.rust.is_some())
        );
        assert!(matches!(&module.items[4], Item::Foreign(value) if value.public));
        assert!(matches!(&module.items[5], Item::Trait(value) if value.public));
        for source in [
            "pub impl Monad for IO {}",
            "let x = pub let y = 1 in y",
            "pub type Box = pub Box",
        ] {
            assert!(parse(source).is_err(), "{source}");
        }
    }

    #[test]
    fn public_open_is_a_reexport_marker() {
        let module = parse("open public Core.Num (add)\nopen public Core.Bool").unwrap();
        let Item::Open {
            public: first_public,
            rust: first_rust,
            selectors: first_selectors,
            ..
        } = &module.items[0]
        else {
            panic!()
        };
        assert!(*first_public && !first_rust);
        assert_eq!(
            first_selectors.clone(),
            Some(vec![ImportSelector {
                name: "add".to_owned(),
                constructors: None,
            }])
        );
        let Item::Open {
            public: second_public,
            selectors: second_selectors,
            ..
        } = &module.items[1]
        else {
            panic!()
        };
        assert!(*second_public && second_selectors.is_none());
        let plain = parse("open Core.Num").unwrap();
        let Item::Open { public, .. } = &plain.items[0] else {
            panic!()
        };
        assert!(!public);
        let rust = parse("open public rust Core.Num").unwrap();
        let Item::Open { public, rust, .. } = &rust.items[0] else {
            panic!()
        };
        assert!(*public && *rust);
        for source in [
            "pub open Core.Num",
            "pub pub open Core.Num",
            "open public unopen Core.Num",
        ] {
            assert!(parse(source).is_err(), "{source}");
        }
    }

    #[test]
    fn unopen_supports_source_ordered_selectors() {
        assert!(matches!(
            parse("-- comment\nunopen Core.Prelude\nlet x = 1")
                .unwrap()
                .items[0],
            Item::Unopen {
                selectors: None,
                ..
            }
        ));
        for source in [
            "let x = 1\nunopen Core.Prelude (abs)",
            "open Core.Num\nunopen Core.Num",
            "unopen Other (Thing, Thing (Make))",
        ] {
            assert!(parse(source).is_ok(), "{source}");
        }
    }

    #[test]
    fn import_selectors_keep_types_and_constructors_separate() {
        for directive in ["open", "unopen"] {
            let module = parse(&format!(
                "{directive} Core.Result (Result, Result (Ok, Err), map)"
            ))
            .unwrap();
            let selectors = match &module.items[0] {
                Item::Open {
                    selectors: Some(selectors),
                    ..
                }
                | Item::Unopen {
                    selectors: Some(selectors),
                    ..
                } => selectors,
                _ => panic!("missing selectors"),
            };
            assert_eq!(selectors.len(), 3);
            assert_eq!(selectors[0].constructors, None);
            assert_eq!(
                selectors[1].constructors,
                Some(vec!["Ok".into(), "Err".into()])
            );
            for list in [
                "()",
                "(Result ())",
                "(Result (Ok,))",
                "(Result,)",
                "(Result (Ok)",
            ] {
                assert!(
                    parse(&format!("{directive} Core.Result {list}")).is_err(),
                    "{list}"
                );
            }
        }
    }

    #[test]
    fn algebraic_declarations_preserve_each_constructor_and_payload() {
        let source = "pub type Result<'a, 'e> = | Ok of 'a | Err of 'e | Empty";
        let module = parse(source).unwrap();
        let Item::Type(declaration) = &module.items[0] else {
            panic!()
        };
        assert!(declaration.public);
        assert_eq!(declaration.parameters, ["a", "e"]);
        assert_eq!(declaration.constructors.len(), 3);
        assert_eq!(declaration.constructors[0].name, "Ok");
        assert!(declaration.constructors[0].payload.is_some());
        assert_eq!(declaration.constructors[1].name, "Err");
        assert!(declaration.constructors[2].payload.is_none());
        for constructor in &declaration.constructors {
            assert!(
                source[constructor.span.start..constructor.span.end].starts_with(&constructor.name)
            );
        }
    }

    #[test]
    fn matches_parse_nullary_payload_and_catch_all_patterns() {
        let module = parse("let f x = match x with | Some (value : I32) -> value | None -> 0\nlet g x = match x with | original -> original\nlet h x = match x with | _ -> 0").unwrap();
        let Item::Let(binding) = &module.items[0] else {
            panic!()
        };
        let ExprKind::Match { arms, .. } = &binding.value.kind else {
            panic!()
        };
        assert_eq!(arms.len(), 2);
        assert!(
            matches!(&arms[0].pattern.kind, PatternKind::Constructor { payload: Some(payload), .. } if matches!(payload.kind, PatternKind::Annotated { .. }))
        );
        assert!(matches!(
            &arms[1].pattern.kind,
            PatternKind::Constructor { payload: None, .. }
        ));
        let Item::Let(binding) = &module.items[1] else {
            panic!()
        };
        assert!(
            matches!(&binding.value.kind, ExprKind::Match { arms, .. } if matches!(&arms[0].pattern.kind, PatternKind::Binding(parameter) if parameter.name == "original"))
        );
        for source in [
            "type T = A |",
            "type T = A of | B",
            "let f x = match x with",
            "let f x = match x with | Some (Some value -> value | None -> 0",
            "let f x = match x with | Some value when -> value | None -> 0",
        ] {
            assert!(parse(source).is_err(), "{source}");
        }
    }

    #[test]
    fn nested_literal_patterns_and_guards_have_precise_spans() {
        let source =
            "let f value = match value with | Some (Ok (-42 : I32)) when true -> 1 | _ -> 0";
        let module = parse(source).unwrap();
        let Item::Let(binding) = &module.items[0] else {
            panic!()
        };
        let ExprKind::Match { arms, .. } = &binding.value.kind else {
            panic!()
        };
        let outer = &arms[0].pattern;
        assert_eq!(
            &source[outer.span.start..outer.span.end],
            "Some (Ok (-42 : I32))"
        );
        let PatternKind::Constructor {
            payload: Some(inner),
            ..
        } = &outer.kind
        else {
            panic!()
        };
        assert_eq!(
            &source[inner.span.start..inner.span.end],
            "(Ok (-42 : I32))"
        );
        let guard = arms[0].guard.as_ref().unwrap();
        assert_eq!(&source[guard.span.start..guard.span.end], "true");
        assert!(arms[1].guard.is_none());
        for literal in ["-42", "42", "true", "false", "\"λ\"", "'λ'", "()"] {
            assert!(parse(&format!("let f x = match x with | {literal} -> 0 | _ -> 1")).is_ok());
        }
        for malformed in [
            "Some (Ok x",
            "Some x y",
            "-true",
            "Some (x, x,)",
            "Some (Ok x) when",
            "Some x | None",
        ] {
            assert!(
                parse(&format!(
                    "let f value = match value with | {malformed} -> 0"
                ))
                .is_err(),
                "{malformed}"
            );
        }
    }

    #[test]
    fn implementations_use_rust_style_generic_headers() {
        let module = parse("impl<'a> Monad for IO<'a> { type Action<'b> = IO<'b>; let pure value = pure value; let bind action next = bind action next }").unwrap();
        assert!(
            matches!(&module.items[0], Item::Impl(value) if value.parameters == ["a"] && matches!(&value.target.kind, TypeKind::Named { path, arguments } if path == &["IO"] && arguments.len() == 1))
        );
        for source in ["impl<'a, 'a> Monad for IO<'a> {}", "impl<> Monad for IO {}"] {
            assert!(parse(source).is_err(), "{source}");
        }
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
        assert_eq!(
            argument.kind,
            ExprKind::Number(crate::numeric::NumericLiteral::integer(2))
        );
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
            "type t = A |",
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
