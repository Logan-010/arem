use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use aremc::infer::{Completion, CompletionKind, CompletionScope};
use aremc::lexer::{Comment, CommentKind, Span, Token, TokenKind};
use aremc::project::ImportableModule;
use aremc::syntax::Item;
use aremgo::DocumentProject;
use lsp_types::{
    CompletionItem, Documentation, Hover, Location, Range, TextDocumentPositionParams, TextEdit,
};

use crate::{Server, completion::Selection, hover_text, text};

struct ImportTarget {
    project: DocumentProject,
    overlays: BTreeMap<PathBuf, String>,
    module: ImportableModule,
    range: Range,
    selector: Option<Selector>,
}

struct Selector {
    name: String,
    owner: Option<String>,
    type_only: bool,
    public: bool,
}

impl Selector {
    fn find<'a>(&self, items: &'a [Completion]) -> Option<&'a Completion> {
        let mut candidates = items.iter().filter(|item| item.name == self.name);
        if let Some(owner) = &self.owner {
            return candidates.find(|item| item.constructor_of.as_ref() == Some(owner));
        }
        // Match the compiler's precedence for a bare selector.
        let item = candidates.min_by_key(|item| match item.kind {
            CompletionKind::Type => 0,
            CompletionKind::Trait => 1,
            _ => 2,
        })?;
        if self.type_only && item.kind != CompletionKind::Type
            || self.public && item.kind == CompletionKind::Trait
        {
            return None;
        }
        Some(item)
    }
}

impl ImportTarget {
    fn exports(&self, prefix: &str) -> CompletionScope {
        self.project
            .module_completion(&self.overlays, &self.module, prefix)
    }
}

impl Server {
    fn import_target(&self, params: &TextDocumentPositionParams) -> Option<ImportTarget> {
        let document = self.documents.get(params.text_document.uri.as_str())?;
        let source = &document.text;
        let cursor = text::offset_at(source, params.position)?;
        let line_end = source[cursor..]
            .find(['\r', '\n'])
            .map_or(source.len(), |end| cursor + end);
        let tokens = aremc::lexer::lex(source)
            .or_else(|_| aremc::lexer::lex(&source[..line_end]))
            .ok()?;
        let before = tokens.partition_point(|token| token.span.start <= cursor);
        let start = tokens[..before].iter().rposition(is_directive)?;
        let directive = directive(&tokens[start..])?;
        let (span, selector) =
            if directive.path_span.start <= cursor && cursor < directive.path_span.end {
                (directive.path_span, None)
            } else {
                let token = tokens.get(before.checked_sub(1)?)?;
                let TokenKind::Identifier(name) = &token.kind else {
                    return None;
                };
                if cursor >= token.span.end {
                    return None;
                }
                let selection = Selection::at(directive.rest, token.span.start, token.span.end)?;
                (
                    token.span,
                    Some(Selector {
                        name: name.clone(),
                        owner: selection.owner,
                        type_only: selection.type_members.is_some(),
                        public: directive.public,
                    }),
                )
            };
        let project = DocumentProject::for_completion(&document.path);
        let overlays = self.overlays();
        let module = project
            .importable_modules(&overlays)
            .into_iter()
            .find(|module| module.name == directive.path)?;
        Some(ImportTarget {
            project,
            overlays,
            module,
            range: text::range(source, span),
            selector,
        })
    }

    pub(super) fn import_definition(
        &self,
        params: &TextDocumentPositionParams,
    ) -> Option<Location> {
        let target = self.import_target(params)?;
        if let Some(selector) = &target.selector {
            let exports = target.exports(&selector.name);
            let item = selector.find(&exports.items)?;
            self.location(&exports.modules, item.definition.as_ref()?)
        } else {
            Some(Location::new(
                self.uri(target.module.path())?,
                Range::default(),
            ))
        }
    }

    pub(super) fn import_hover(&self, params: &TextDocumentPositionParams) -> Option<Hover> {
        let target = self.import_target(params)?;
        let value = if let Some(selector) = &target.selector {
            let exports = target.exports(&selector.name);
            let item = selector.find(&exports.items)?;
            let mut value = signature(item);
            if let Some(docs) = item.definition.as_ref().and_then(|definition| {
                aremdoc::FunctionDocs::new(exports.modules.get(&definition.module)?)?
                    .at(definition.span)
            }) {
                value.push_str("\n\n");
                value.push_str(&docs);
            }
            value
        } else {
            module_preview(&target.module.name, &target.exports("").items)
        };
        Some(hover_text(value, target.range))
    }

    pub(super) fn resolve_completion(&self, mut item: CompletionItem) -> CompletionItem {
        if let Some(preview) = self.import_completion_preview(&item) {
            item.documentation = Some(Documentation::String(preview));
        }
        item
    }

    fn import_completion_preview(&self, item: &CompletionItem) -> Option<String> {
        let data = item.data.as_ref()?;
        let path: Vec<String> = serde_json::from_value(data.get("importPath")?.clone()).ok()?;
        let document = self.documents.get(data.get("uri")?.as_str()?)?;
        let project = DocumentProject::for_completion(&document.path);
        let overlays = self.overlays();
        let modules = project.importable_modules(&overlays);
        if let Some(module) = modules.iter().find(|module| module.name == path) {
            let exports = project.module_completion(&overlays, module, "");
            return Some(module_preview(&path, &exports.items));
        }
        let children: BTreeSet<_> = modules
            .iter()
            .filter_map(|module| module.name.strip_prefix(path.as_slice())?.first())
            .collect();
        (!children.is_empty()).then(|| {
            let heading = format!("Modules under {}", path.join("."));
            preview(
                heading,
                children.iter().map(|name| (*name).clone()),
                children.len(),
            )
        })
    }
}

fn signature(item: &Completion) -> String {
    match (&item.detail, item.kind) {
        (Some(detail), CompletionKind::Type | CompletionKind::Trait) => detail.clone(),
        (Some(detail), _) => format!("{} : {detail}", item.name),
        (None, _) => item.name.clone(),
    }
}

fn module_preview(path: &[String], exports: &[Completion]) -> String {
    preview(
        format!("Module {}", path.join(".")),
        exports.iter().map(signature),
        exports.len(),
    )
}

fn preview(mut heading: String, entries: impl Iterator<Item = String>, count: usize) -> String {
    use std::fmt::Write;

    const LIMIT: usize = 16;
    if count != 0 {
        heading.push('\n');
    }
    for entry in entries.take(LIMIT) {
        let _ = write!(heading, "\n{entry}");
    }
    if count > LIMIT {
        let _ = write!(heading, "\n… and {} more", count - LIMIT);
    }
    heading
}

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
