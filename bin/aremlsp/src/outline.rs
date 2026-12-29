use aremc::lexer::{Span, Token, TokenKind, lex_with_comments};
use aremc::parser::parse;
use aremc::syntax::{Binding, ExprKind, Item};
use lsp_types::{DocumentSymbol, FoldingRange, FoldingRangeKind, SymbolKind};

use crate::text;

pub(super) fn symbols(source: &str) -> Option<Vec<DocumentSymbol>> {
    let module = parse(source).ok()?;
    let lexed = lex_with_comments(source).ok()?;
    let outline = Outline {
        lines: text::LineIndex::new(source),
        tokens: &lexed.tokens,
    };
    let mut symbols = Vec::new();
    for item in module.items {
        match item {
            Item::Let(bindings) => symbols.extend(
                bindings
                    .iter()
                    .map(|binding| outline.binding(binding, SymbolKind::FUNCTION)),
            ),
            Item::Test(test) => {
                // `test` is contextual, so skip the header token even when
                // the test itself is named `test`.
                let selection = outline.name(
                    &test.name,
                    Span {
                        start: test.span.start + "test".len(),
                        end: test.body.span.start,
                    },
                );
                symbols.push(outline.symbol(
                    &test.name,
                    SymbolKind::FUNCTION,
                    test.span,
                    selection,
                    Vec::new(),
                ));
            }
            Item::Foreign(function) => symbols.push(outline.symbol(
                &function.name,
                SymbolKind::FUNCTION,
                function.span,
                function.name_span,
                Vec::new(),
            )),
            Item::ForeignMacro(mac) => {
                symbols.push(outline.named(&mac.name, SymbolKind::FUNCTION, mac.span))
            }
            Item::Type(declaration) => {
                let kind = if declaration.fields.is_some() {
                    SymbolKind::STRUCT
                } else if declaration.rust.is_some() {
                    SymbolKind::CLASS
                } else {
                    SymbolKind::ENUM
                };
                let children = declaration
                    .fields
                    .iter()
                    .flatten()
                    .map(|field| outline.named(&field.name, SymbolKind::FIELD, field.span))
                    .chain(declaration.constructors.iter().map(|variant| {
                        outline.named(&variant.name, SymbolKind::ENUM_MEMBER, variant.span)
                    }))
                    .collect();
                symbols.push(outline.symbol(
                    &declaration.name,
                    kind,
                    declaration.span,
                    declaration.name_span,
                    children,
                ));
            }
            Item::Trait(definition) => {
                let mut children: Vec<_> = definition
                    .associated
                    .iter()
                    .map(|ty| outline.named(&ty.name, SymbolKind::TYPE_PARAMETER, ty.span))
                    .collect();
                for (name, signature) in &definition.methods {
                    let before_signature = outline
                        .tokens
                        .partition_point(|token| token.span.start < signature.span.start);
                    let header = &outline.tokens[..before_signature];
                    if let Some((index, token)) =
                        header.iter().enumerate().rev().find(|(_, token)| {
                            is_name(token, name) && token.span.start >= definition.span.start
                        })
                    {
                        let start = index
                            .checked_sub(1)
                            .map_or(token.span.start, |prior| header[prior].span.start);
                        children.push(outline.symbol(
                            name,
                            SymbolKind::METHOD,
                            Span {
                                start,
                                end: signature.span.end,
                            },
                            token.span,
                            Vec::new(),
                        ));
                    }
                }
                children.sort_by_key(|child| child.range.start);
                let selection = outline.name(&definition.name, definition.span);
                symbols.push(outline.symbol(
                    &definition.name,
                    SymbolKind::INTERFACE,
                    definition.span,
                    selection,
                    children,
                ));
            }
            Item::Impl(implementation) => {
                let children = implementation
                    .associated
                    .iter()
                    .map(|ty| outline.named(&ty.name, SymbolKind::TYPE_PARAMETER, ty.span))
                    .chain(
                        implementation
                            .methods
                            .iter()
                            .map(|method| outline.binding(method, SymbolKind::METHOD)),
                    )
                    .collect();
                let trait_name = implementation.trait_path.join(".");
                let last = implementation.trait_path.last()?;
                let selection = outline.name(
                    last,
                    Span {
                        start: implementation.span.start,
                        end: implementation.target.span.start,
                    },
                );
                let target =
                    &source[implementation.target.span.start..implementation.target.span.end];
                symbols.push(outline.symbol(
                    &format!("{trait_name} for {target}"),
                    SymbolKind::OBJECT,
                    implementation.span,
                    selection,
                    children,
                ));
            }
            Item::Open { .. } | Item::Unopen { .. } => {}
        }
    }
    Some(symbols)
}

struct Outline<'a> {
    lines: text::LineIndex<'a>,
    tokens: &'a [Token],
}

impl Outline<'_> {
    fn name(&self, name: &str, span: Span) -> Span {
        let start = self
            .tokens
            .partition_point(|token| token.span.start < span.start);
        self.tokens[start..]
            .iter()
            .take_while(|token| token.span.end <= span.end)
            .find(|token| is_name(token, name))
            .map_or(
                Span {
                    start: span.start,
                    end: span.start,
                },
                |token| token.span,
            )
    }

    fn named(&self, name: &str, kind: SymbolKind, span: Span) -> DocumentSymbol {
        self.symbol(name, kind, span, self.name(name, span), Vec::new())
    }

    fn binding(&self, binding: &Binding, kind: SymbolKind) -> DocumentSymbol {
        let kind = if kind == SymbolKind::FUNCTION
            && binding.parameters.is_empty()
            && !matches!(binding.value.kind, ExprKind::Function { .. })
        {
            SymbolKind::VARIABLE
        } else {
            kind
        };
        self.symbol(
            &binding.name,
            kind,
            binding.span,
            binding.name_span,
            Vec::new(),
        )
    }

    #[allow(deprecated)]
    fn symbol(
        &self,
        name: &str,
        kind: SymbolKind,
        span: Span,
        selection: Span,
        children: Vec<DocumentSymbol>,
    ) -> DocumentSymbol {
        DocumentSymbol {
            name: name.into(),
            detail: None,
            kind,
            tags: None,
            deprecated: None,
            range: self.lines.range(span),
            selection_range: self.lines.range(selection),
            children: (!children.is_empty()).then_some(children),
        }
    }
}

fn is_name(token: &Token, name: &str) -> bool {
    matches!(&token.kind, TokenKind::Identifier(identifier) if identifier == name)
}

pub(super) fn folds(source: &str) -> Option<Vec<FoldingRange>> {
    let lexed = lex_with_comments(source).ok()?;
    let lines = text::LineIndex::new(source);
    let mut folds = Vec::new();
    let mut fold = |span, kind| {
        let range = lines.range(span);
        if range.start.line < range.end.line {
            folds.push(FoldingRange {
                start_line: range.start.line,
                end_line: range.end.line,
                kind,
                ..FoldingRange::default()
            });
        }
    };
    for comment in lexed.comments {
        fold(comment.span, Some(FoldingRangeKind::Comment));
    }
    if let Ok(module) = parse(source) {
        let mut imports = None::<Span>;
        for item in module.items {
            let span = item.span();
            if matches!(item, Item::Open { .. } | Item::Unopen { .. }) {
                imports = Some(Span {
                    start: imports.map_or(span.start, |group| group.start),
                    end: span.end,
                });
            } else {
                if let Some(group) = imports.take() {
                    fold(group, Some(FoldingRangeKind::Imports));
                }
                fold(span, None);
            }
        }
        if let Some(group) = imports {
            fold(group, Some(FoldingRangeKind::Imports));
        }
    }
    folds.sort_by_key(|fold| (fold.start_line, fold.end_line));
    Some(folds)
}
