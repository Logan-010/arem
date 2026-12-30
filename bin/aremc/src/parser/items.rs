//! Declaration parsing: items, bindings, parameters, and type declarations.

use super::*;
use crate::syntax::{RustAttribute, RustAttributeKind};

impl Parser<'_> {
    pub(super) fn module(mut self, through: Option<usize>) -> Result<Module, ParseError> {
        let mut items: Vec<Item> = Vec::new();
        while self.peek().is_some() {
            if through.is_some_and(|end| items.last().is_some_and(|item| item.span().end >= end)) {
                break;
            }
            if self.eat(&TokenKind::DoubleSemicolon) {
                continue;
            }
            let item_start = self.position().start;
            let rust_attributes = self.rust_attributes(true)?;
            let public = self.eat(&TokenKind::Pub);
            if !rust_attributes.is_empty()
                && !matches!(self.peek(), Some(TokenKind::Type | TokenKind::Opaque))
            {
                return Err(self.error("Rust attributes require a source-defined type"));
            }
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
                // `pub` applies to the whole binding group: every `and` member
                // of one declaration shares the declaration's visibility.
                let mut bindings = self.binding()?;
                for binding in &mut bindings {
                    binding.public = public;
                }
                bindings[0].span.start = item_start;
                items.push(Item::Let(bindings));
            } else if matches!(self.peek(), Some(TokenKind::Identifier(word)) if word == "test") {
                self.bump()?;
                let name = self.identifier()?;
                if name.contains('\'')
                    || matches!(name.as_str(), "self" | "Self" | "super" | "crate")
                {
                    return Err(self.error("test name must be a Rust-compatible identifier"));
                }
                self.expect(&TokenKind::Equal, "= after test name")?;
                let body = self.expression(0)?;
                items.push(Item::Test(crate::syntax::TestDeclaration {
                    name,
                    span: Span {
                        start: item_start,
                        end: body.span.end,
                    },
                    body,
                }));
            } else if matches!(self.peek(), Some(TokenKind::Type | TokenKind::Opaque)) {
                let mut declaration = self.type_declaration(false)?;
                declaration.public = public;
                declaration.span.start = item_start;
                declaration.rust_attributes = rust_attributes;
                items.push(Item::Type(declaration));
            } else if self.peek() == Some(&TokenKind::Foreign) {
                self.bump()?;
                let start = item_start;
                let macro_keyword = |token: &TokenKind| matches!(token, TokenKind::Identifier(name) if name == "macro");
                let next = self.tokens.get(self.cursor + 1).map(|token| &token.kind);
                if next.is_some_and(macro_keyword)
                    && (self.peek() == Some(&TokenKind::Unsafe)
                        || matches!(self.peek(), Some(TokenKind::Identifier(word)) if word == "safe"))
                {
                    return Err(self.error(
                        "use `foreign macro` and put unsafe invocations inside `unsafe (...)`",
                    ));
                }
                // `pure` remains a valid name in `foreign pure : ...`.
                let postfix_pure = matches!(self.peek(), Some(TokenKind::Identifier(word)) if word == "pure")
                    && matches!(
                        next,
                        Some(
                            TokenKind::Identifier(_)
                                | TokenKind::Async
                                | TokenKind::Type
                                | TokenKind::Trait
                        )
                    );
                if postfix_pure {
                    self.bump()?;
                    if pure_foreign {
                        return Err(self.error("declare foreign purity only once"));
                    }
                }
                if self.peek().is_some_and(macro_keyword) {
                    if pure_foreign || public {
                        return Err(self.error("foreign macros are module-local; write `foreign macro` or `foreign pure macro`"));
                    }
                    self.bump()?; // macro
                    let name = self.identifier()?;
                    self.expect(&TokenKind::Equal, "= before Rust macro path")?;
                    self.expect(&TokenKind::Rust, "rust")?;
                    let rust = self.string_literal()?;
                    items.push(Item::ForeignMacro(ForeignMacroDeclaration {
                        name,
                        rust,
                        pure: postfix_pure,
                        span: Span {
                            start,
                            end: self.previous_end(),
                        },
                    }));
                } else if self.peek() == Some(&TokenKind::Type) {
                    if pure_foreign || postfix_pure {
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
                    let pure_foreign = pure_foreign || postfix_pure;
                    let asynchronous = self.eat(&TokenKind::Async);
                    if asynchronous && (pure_foreign || public) {
                        return Err(self.error(
                            "foreign async declarations are module-local and cannot be pure",
                        ));
                    }
                    let name_span = self.position();
                    let name = self.identifier()?;
                    let type_parameters = self.binding_type_parameters()?;
                    self.expect(&TokenKind::Colon, ": after foreign name")?;
                    let signature = self.type_expression()?;
                    self.expect(&TokenKind::Equal, "= before Rust path")?;
                    self.expect(&TokenKind::Rust, "rust")?;
                    let rust = self.string_literal()?;
                    items.push(Item::Foreign(ForeignDeclaration {
                        public,
                        pure: pure_foreign,
                        asynchronous,
                        name,
                        name_span,
                        type_parameters,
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
                        methods.push(self.impl_method()?);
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

    pub(super) fn import_selectors(&mut self) -> Result<Option<Vec<ImportSelector>>, ParseError> {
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

    pub(super) fn string_literal(&mut self) -> Result<String, ParseError> {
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

    fn rust_attributes(&mut self, allow_derive: bool) -> Result<Vec<RustAttribute>, ParseError> {
        let mut attributes = Vec::new();
        while self.peek() == Some(&TokenKind::Hash) {
            let start = self.bump()?.span.start;
            self.expect(&TokenKind::LeftBracket, "[ after #")?;
            let rust = self.eat(&TokenKind::Rust);
            if !rust {
                self.expect(&TokenKind::Identifier("derive".into()), "rust or derive")?;
                if !allow_derive {
                    return Err(self.error("derive applies to a type, not its fields or variants"));
                }
            }
            self.expect(&TokenKind::LeftParen, "( before Rust attribute paths")?;
            let path = self.string_literal()?;
            let kind = if rust {
                if path == "derive" {
                    return Err(self.error("use #[derive(...)] for Rust derives"));
                }
                let arguments = if self.eat(&TokenKind::Comma) {
                    let span = self.position();
                    let text = self.string_literal()?;
                    let tokens =
                        text.parse::<proc_macro2::TokenStream>()
                            .map_err(|_| ParseError {
                                span,
                                message: "expected balanced Rust attribute arguments".into(),
                            })?;
                    Some(tokens.to_string())
                } else {
                    None
                };
                RustAttributeKind::Attribute { path, arguments }
            } else {
                let mut paths = vec![path];
                while self.eat(&TokenKind::Comma) {
                    paths.push(self.string_literal()?);
                }
                RustAttributeKind::Derive(paths)
            };
            self.expect(&TokenKind::RightParen, ") after Rust attribute arguments")?;
            self.expect(&TokenKind::RightBracket, "] after Rust attribute")?;
            attributes.push(RustAttribute {
                span: Span {
                    start,
                    end: self.previous_end(),
                },
                kind,
            });
        }
        Ok(attributes)
    }

    pub(super) fn type_parameters(&mut self) -> Result<Vec<String>, ParseError> {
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

    pub(super) fn type_declaration(
        &mut self,
        foreign: bool,
    ) -> Result<TypeDeclaration, ParseError> {
        let start = self.position().start;
        let opaque = self.eat(&TokenKind::Opaque) || foreign;
        self.expect(&TokenKind::Type, "type")?;
        let name_span = self.position();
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
                let rust_attributes = self.rust_attributes(false)?;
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
                    rust_attributes,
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
                let rust_attributes = self.rust_attributes(false)?;
                let name = self.identifier()?;
                let payload = if self.eat(&TokenKind::Of) {
                    Some(self.type_expression()?)
                } else {
                    None
                };
                constructors.push(ConstructorDeclaration {
                    rust_attributes,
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
            rust_attributes: Vec::new(),
            public: false,
            name,
            name_span,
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

    pub(super) fn field_separator(&mut self) -> bool {
        self.eat(&TokenKind::Semicolon) || self.eat(&TokenKind::Comma)
    }

    pub(super) fn binding_type_parameters(&mut self) -> Result<Vec<GenericParameter>, ParseError> {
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

    /// A `let` binding, or a mutual recursive chain when `rec` members are
    /// joined by `and`. All members of a chain share the group's recursion.
    pub(super) fn binding(&mut self) -> Result<Vec<Binding>, ParseError> {
        let start = self.position().start;
        self.expect(&TokenKind::Let, "let")?;
        let recursive = self.eat(&TokenKind::Rec);
        let mut bindings = vec![self.binding_member(recursive)?];
        while self.peek() == Some(&TokenKind::And) {
            let and_token = self.bump()?;
            if !recursive {
                return Err(ParseError {
                    span: and_token.span,
                    message: "binding chains joined by `and` require `let rec`".into(),
                });
            }
            let member = self.binding_member(true)?;
            if bindings.iter().any(|existing| existing.name == member.name) {
                return Err(ParseError {
                    span: Span {
                        start: member.span.start,
                        end: member.span.start + member.name.len(),
                    },
                    message: format!("duplicate name `{}` in a `let rec` chain", member.name),
                });
            }
            bindings.push(member);
        }
        bindings[0].span.start = start;
        Ok(bindings)
    }

    /// One member of a binding chain: name, generic header, parameters,
    /// optional annotation, and value. The leading `let`/`rec` belong to the
    /// chain, not the member.
    fn binding_member(&mut self, recursive: bool) -> Result<Binding, ParseError> {
        let async_start = self.position().start;
        let asynchronous = self.eat(&TokenKind::Async);
        let name_span = self.position();
        let start = name_span.start;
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
        let mut annotation = if self.eat(&TokenKind::Colon) {
            Some(self.type_expression()?)
        } else {
            None
        };
        self.expect(&TokenKind::Equal, "= after binding name and parameters")?;
        let mut value = Box::new(self.expression(0)?);
        let end = value.span.end;
        if asynchronous {
            if let Some(annotation) = annotation.take() {
                let start = annotation.span.start;
                value = Box::new(Expr {
                    kind: ExprKind::Annotated {
                        expression: value,
                        annotation,
                    },
                    span: Span { start, end },
                });
            }
            value = Box::new(Expr {
                kind: ExprKind::Async(value),
                span: Span {
                    start: async_start,
                    end,
                },
            });
        }
        Ok(Binding {
            public: false,
            name,
            name_span,
            recursive,
            type_parameters,
            outlives,
            parameters,
            annotation,
            value,
            span: Span { start, end },
        })
    }

    /// A single trait implementation method. Unlike top-level bindings, impl
    /// methods cannot be `and`-chained: each is checked against its own trait
    /// signature in the module environment, so there is no shared binding
    /// scope for the chain to occupy.
    fn impl_method(&mut self) -> Result<Binding, ParseError> {
        let start = self.position().start;
        self.expect(&TokenKind::Let, "let")?;
        let recursive = self.eat(&TokenKind::Rec);
        let mut member = self.binding_member(recursive)?;
        if self.peek() == Some(&TokenKind::And) {
            return Err(self.error(
                "trait implementation methods cannot be joined by `and`; define each method separately",
            ));
        }
        member.span.start = start;
        Ok(member)
    }

    pub(super) fn parameter(&mut self) -> Result<Pattern, ParseError> {
        let start = self.position().start;
        // Unparenthesized parameters are plain bindings.
        match self.peek() {
            Some(TokenKind::Underscore) => {
                let token = self.bump()?;
                let binding = Parameter {
                    name: "_".into(),
                    annotation: None,
                    span: token.span,
                };
                return Ok(Pattern {
                    kind: PatternKind::Binding(binding),
                    span: token.span,
                });
            }
            Some(TokenKind::Identifier(name)) if is_binding_name(name) => {
                let name = name.clone();
                self.bump()?;
                let span = Span {
                    start,
                    end: self.previous_end(),
                };
                return Ok(Pattern {
                    kind: PatternKind::Binding(Parameter {
                        name,
                        annotation: None,
                        span,
                    }),
                    span,
                });
            }
            _ => {}
        }
        if !self.eat(&TokenKind::LeftParen) {
            return Err(self.error("expected a parameter pattern"));
        }
        if self.eat(&TokenKind::RightParen) {
            return Ok(Pattern {
                kind: PatternKind::Literal(crate::syntax::PatternLiteral::Unit),
                span: Span {
                    start,
                    end: self.previous_end(),
                },
            });
        }
        // `(x)` and `(x : T)` keep the classic annotated-binding shape; any
        // other parenthesized parameter is a pattern.
        let bare = self
            .tokens
            .get(self.cursor)
            .zip(self.tokens.get(self.cursor + 1))
            .is_some_and(|(first, second)| {
                matches!(first.kind, TokenKind::Underscore)
                    || matches!(&first.kind, TokenKind::Identifier(name) if is_binding_name(name))
            } && matches!(second.kind, TokenKind::Colon | TokenKind::RightParen))
        ;
        if bare {
            let name = if self.eat(&TokenKind::Underscore) {
                "_".into()
            } else {
                self.identifier()?
            };
            let annotation = if self.eat(&TokenKind::Colon) {
                Some(self.type_expression()?)
            } else {
                None
            };
            self.expect(&TokenKind::RightParen, ") after parameter")?;
            let span = Span {
                start,
                end: self.previous_end(),
            };
            return Ok(Pattern {
                kind: PatternKind::Binding(Parameter {
                    name,
                    annotation,
                    span,
                }),
                span,
            });
        }
        let mut pattern = self.pattern_top()?;
        if self.eat(&TokenKind::Comma) {
            let mut elements = vec![pattern, self.pattern_top()?];
            while self.eat(&TokenKind::Comma) {
                elements.push(self.pattern_top()?);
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
            let span = Span {
                start,
                end: annotation.span.end,
            };
            pattern = Pattern {
                kind: PatternKind::Annotated {
                    pattern: Box::new(pattern),
                    annotation,
                },
                span,
            };
        }
        self.expect(&TokenKind::RightParen, ") after parameter")?;
        pattern.span = Span {
            start,
            end: self.previous_end(),
        };
        Ok(pattern)
    }
}

fn is_binding_name(name: &str) -> bool {
    name.starts_with(char::is_lowercase) || name.starts_with('_')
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
