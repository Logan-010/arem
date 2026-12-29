use aremc::lexer::{Comment, CommentKind, Span, Token, TokenKind};
use aremc::syntax::Item;
use lsp_types::TextEdit;

use crate::text;

pub(super) struct Directive<'a> {
    pub path: Vec<String>,
    pub path_span: Span,
    pub public: bool,
    pub hide: bool,
    pub rest: &'a [Token],
}

/// Read an import header even when its selectors are unfinished.
pub(super) fn directive(tokens: &[Token]) -> Option<Directive<'_>> {
    let (keyword, rest) = tokens.split_first()?;
    let hide = match keyword.kind {
        TokenKind::Open => false,
        TokenKind::Unopen => true,
        _ => return None,
    };
    let public = rest
        .first()
        .is_some_and(|token| token.kind == TokenKind::Public);
    let rest = if public { &rest[1..] } else { rest };
    let [
        Token {
            kind: TokenKind::Identifier(first),
            span,
        },
        following @ ..,
    ] = rest
    else {
        return None;
    };
    let mut path = vec![first.clone()];
    let mut path_span = *span;
    let mut rest = following;
    while let [
        Token {
            kind: TokenKind::Dot,
            ..
        },
        Token {
            kind: TokenKind::Identifier(name),
            span,
        },
        following @ ..,
    ] = rest
    {
        path.push(name.clone());
        path_span.end = span.end;
        rest = following;
    }
    Some(Directive {
        path,
        path_span,
        public,
        hide,
        rest,
    })
}

pub(super) fn is_directive(token: &Token) -> bool {
    matches!(token.kind, TokenKind::Open | TokenKind::Unopen)
}

pub(super) fn newline(source: &str) -> &'static str {
    if source.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    }
}

pub(super) fn extend_selector(
    source: &str,
    tokens: &[Token],
    previous_end: usize,
    path: &str,
    selector: &str,
) -> Option<TextEdit> {
    let prior = &tokens[..tokens.partition_point(|token| token.span.end <= previous_end)];
    if let Some(index) = prior.iter().rposition(is_directive)
        && let Some(open) = directive(&prior[index..])
        && !open.public
        && !open.hide
        && open.path.join(".") == path
        && let [
            Token {
                kind: TokenKind::LeftParen,
                ..
            },
            ..,
            last,
            close,
        ] = open.rest
        && close.kind == TokenKind::RightParen
        && close.span.end == previous_end
        && aremc::parser::parse(&source[prior[index].span.start..previous_end]).is_ok()
    {
        // Extend only the immediately preceding private open: editing an
        // earlier or public open could change other declarations or exports.
        return Some(insert(source, last.span.end, format!(", {selector}")));
    }
    None
}

pub(super) fn add_selector(
    source: &str,
    comments: &[Comment],
    previous_end: usize,
    declaration: usize,
    path: &str,
    selector: &str,
) -> TextEdit {
    let newline = newline(source);
    let anchor = comments
        .iter()
        .find(|comment| {
            comment.span.start >= previous_end
                && comment.span.end <= declaration
                && (comment.kind == CommentKind::Documentation
                    || source[previous_end..comment.span.start].contains(['\r', '\n']))
        })
        .map_or(declaration, |comment| comment.span.start);
    let line_start = source[..anchor]
        .rfind(['\r', '\n'])
        .map_or(0, |end| end + 1);
    let (offset, leading) = if previous_end == 0 {
        (0, "")
    } else if line_start >= previous_end && source[line_start..anchor].trim().is_empty() {
        (line_start, "")
    } else {
        (anchor, newline)
    };
    insert(
        source,
        offset,
        format!("{leading}open {path} ({selector}){newline}"),
    )
}

fn insert(source: &str, offset: usize, replacement: String) -> TextEdit {
    TextEdit::new(
        text::range(
            source,
            Span {
                start: offset,
                end: offset,
            },
        ),
        replacement,
    )
}

/// Sort and deduplicate selectors without moving import directives or comments.
pub(super) fn organize(source: &str) -> Option<Vec<TextEdit>> {
    use std::collections::{BTreeMap, BTreeSet};

    let module = aremc::parser::parse(source).ok()?;
    let lexed = aremc::lexer::lex_with_comments(source).ok()?;
    let mut edits = Vec::new();
    for item in module.items {
        let (selectors, span) = match item {
            Item::Open {
                selectors: Some(selectors),
                rust: false,
                span,
                ..
            }
            | Item::Unopen {
                selectors: Some(selectors),
                span,
                ..
            } => (selectors, span),
            _ => continue,
        };
        let start = lexed
            .tokens
            .partition_point(|token| token.span.start < span.start);
        let open = directive(&lexed.tokens[start..])?;
        let first = open.rest.first()?;
        let range = Span {
            start: first.span.start,
            end: span.end,
        };
        let original = &source[range.start..range.end];
        if original.contains(['\r', '\n'])
            || lexed
                .comments
                .iter()
                .any(|comment| comment.span.start >= range.start && comment.span.end <= range.end)
        {
            continue;
        }
        let mut names = BTreeSet::new();
        let mut constructors: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for selector in selectors {
            match selector.constructors {
                Some(members) => constructors
                    .entry(selector.name)
                    .or_default()
                    .extend(members),
                None => {
                    names.insert(selector.name);
                }
            }
        }
        let mut selectors: Vec<_> = names
            .into_iter()
            .chain(constructors.into_iter().map(|(name, members)| {
                format!(
                    "{name} ({})",
                    members.into_iter().collect::<Vec<_>>().join(", ")
                )
            }))
            .collect();
        selectors.sort_unstable();
        let replacement = format!("({})", selectors.join(", "));
        if original != replacement {
            edits.push(TextEdit::new(text::range(source, range), replacement));
        }
    }
    Some(edits)
}
