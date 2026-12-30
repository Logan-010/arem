use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use aremc::infer::{COMPLETION_PROBE, Completion, CompletionKind, CompletionSite};
use aremc::lexer::{CommentKind, Span, Token, TokenKind, lex, lex_with_comments};
use aremc::project::SourceModule;
use lsp_types::{
    CompletionItem, CompletionItemKind, CompletionTextEdit, Documentation, Range,
    TextDocumentPositionParams, TextEdit,
};

use crate::{Server, imports, text};

impl Server {
    pub(super) fn complete(
        &self,
        params: TextDocumentPositionParams,
    ) -> Option<Vec<CompletionItem>> {
        let document = self.documents.get(params.text_document.uri.as_str())?;
        let source = &document.text;
        let cursor = text::offset_at(source, params.position)?;
        let start = source[..cursor]
            .char_indices()
            .rev()
            .take_while(|&(_, ch)| identifier_char(ch))
            .last()
            .map_or(cursor, |(index, _)| index);
        let end = cursor
            + source[cursor..]
                .find(|ch| !identifier_char(ch))
                .unwrap_or(source.len() - cursor);
        let prefix = &source[start..cursor];
        let range = text::range(source, Span { start, end });
        let Ok(lexed) = lex_with_comments(source).or_else(|_| lex_with_comments(&source[..cursor]))
        else {
            return Some(Vec::new());
        };
        if lexed.comments.iter().any(|comment| {
            comment.span.start <= cursor
                && (cursor < comment.span.end
                    || cursor == comment.span.end && comment.kind == CommentKind::Line)
        }) || lexed.tokens.iter().any(|token| {
            token.span.start < cursor
                && cursor < token.span.end
                && matches!(token.kind, TokenKind::String(_) | TokenKind::Character(_))
        }) {
            return Some(Vec::new());
        }
        let before = &lexed.tokens[..lexed
            .tokens
            .partition_point(|token| token.span.end <= start)];
        let (qualifier, before) = qualifier(before);
        let mut overlays = self.overlays();
        let project = aremgo::DocumentProject::for_completion(&document.path);
        if qualifier.is_empty()
            && let Some(index) = before.iter().rposition(imports::is_directive)
            && let Some(directive) = imports::directive(&lexed.tokens[index..])
            && let Some(selection) = Selection::at(directive.rest, start, end)
        {
            let module = project
                .importable_modules(&overlays)
                .into_iter()
                .find(|module| module.name == directive.path)?;
            let exports = project.module_completion(
                &overlays,
                &module,
                if selection.type_members.is_some() {
                    ""
                } else {
                    prefix
                },
            );
            let owners: BTreeSet<_> =
                selection
                    .type_members
                    .as_ref()
                    .map_or_else(BTreeSet::new, |members| {
                        let mut owners = BTreeMap::<_, BTreeSet<_>>::new();
                        for item in &exports.items {
                            if let Some(owner) = &item.constructor_of {
                                owners
                                    .entry(owner.clone())
                                    .or_default()
                                    .insert(item.name.clone());
                            }
                        }
                        owners
                            .into_iter()
                            .filter_map(|(owner, constructors)| {
                                members.is_subset(&constructors).then_some(owner)
                            })
                            .collect()
                    });
            let mut candidates = Vec::new();
            let mut replacements = Vec::new();
            for item in exports.items {
                if !item.name.starts_with(prefix)
                    || directive.public && item.kind == CompletionKind::Trait
                {
                    continue;
                }
                let selector = if selection.type_members.is_some() {
                    if item.kind != CompletionKind::Type || !owners.contains(&item.name) {
                        continue;
                    }
                    item.name.clone()
                } else {
                    let selector = match (&selection.owner, &item.constructor_of) {
                        (Some(owner), Some(exported)) if owner == exported => item.name.clone(),
                        (Some(_), _) => continue,
                        (None, _) => selector(&item),
                    };
                    if selection
                        .selected
                        .contains(&(item.constructor_of.clone(), item.name.clone()))
                    {
                        continue;
                    }
                    selector
                };
                replacements.push(selector);
                candidates.push(item);
            }
            let mut items = documented_items(candidates.into_iter(), &exports.modules, range);
            for (item, replacement) in items.iter_mut().zip(replacements) {
                item.text_edit = Some(replace(range, replacement));
            }
            return Some(items);
        }
        let before = if let Some((
            Token {
                kind: TokenKind::Public,
                ..
            },
            before,
        )) = before.split_last()
        {
            before
        } else {
            before
        };
        if let Some(token) = before.last() {
            if token.kind == TokenKind::Rust
                && before
                    .iter()
                    .rev()
                    .nth(1)
                    .is_some_and(|token| token.kind == TokenKind::Open)
            {
                return Some(Vec::new());
            }
            if imports::is_directive(token) {
                let mut items = if token.kind == TokenKind::Unopen {
                    let mut opened: BTreeSet<_> = before[..before.len() - 1]
                        .iter()
                        .enumerate()
                        .filter(|(_, token)| token.kind == TokenKind::Open)
                        .filter_map(|(index, _)| {
                            imports::directive(&before[index..]).map(|open| open.path)
                        })
                        .collect();
                    opened.insert(vec!["Core".into(), "Prelude".into()]);
                    path_items(opened.iter().map(Vec::as_slice), &qualifier, prefix, range)
                } else {
                    module_items(
                        &project.importable_modules(&overlays),
                        &qualifier,
                        prefix,
                        range,
                    )
                    .collect()
                };
                for item in &mut items {
                    let mut path = qualifier.clone();
                    path.push(item.label.clone());
                    item.detail = Some(path.join("."));
                    item.data = Some(serde_json::json!({
                        "importPath": path,
                        "uri": params.text_document.uri.as_str(),
                    }));
                }
                return Some(items);
            }
        }
        let mut probe_text = source.clone();
        probe_text.replace_range(start..end, COMPLETION_PROBE);
        let probe = Span {
            start,
            end: start + COMPLETION_PROBE.len(),
        };
        overlays.insert(document.path.clone(), probe_text.clone());
        let scope = project
            .completion_scope(&overlays, probe)
            .or_else(|_| {
                // Broken syntax after the cursor need not prevent completing the
                // current expression when it can be parsed up to the probe.
                probe_text.truncate(probe.end);
                close_delimiters(&mut probe_text);
                overlays.insert(document.path.clone(), probe_text);
                project.completion_scope(&overlays, probe)
            })
            .unwrap_or_default();
        let mut items = documented_items(
            scope
                .items
                .into_iter()
                .filter(|item| item.name.starts_with(prefix)),
            &scope.modules,
            range,
        );
        if !matches!(
            scope.site,
            CompletionSite::Type | CompletionSite::Trait | CompletionSite::Value
        ) {
            return Some(items);
        }

        overlays.insert(document.path.clone(), source.clone());
        let modules = project.importable_modules(&overlays);
        let in_scope: BTreeSet<_> = items.iter().map(|item| item.label.clone()).collect();
        items.extend(
            module_items(&modules, &qualifier, prefix, range)
                .filter(|item| !in_scope.contains(&item.label)),
        );
        let Some((declaration, previous_end)) = scope.declaration else {
            return Some(items);
        };
        if qualifier.is_empty() && prefix.is_empty() {
            return Some(items);
        }
        for module in &modules {
            if !qualifier.is_empty() && module.name != qualifier {
                continue;
            }
            let opened = scope.opened.contains(&module.name);
            let path = module.name.join(".");
            let exports = project.module_completion(&overlays, module, prefix);
            let mut selectors = BTreeMap::new();
            let candidates: Vec<_> = exports
                .items
                .into_iter()
                .filter(|item| {
                    !in_scope.contains(&item.name)
                        && match scope.site {
                            CompletionSite::Type => item.kind == CompletionKind::Type,
                            CompletionSite::Trait => item.kind == CompletionKind::Trait,
                            _ => matches!(
                                item.kind,
                                CompletionKind::Value
                                    | CompletionKind::Function
                                    | CompletionKind::Constructor
                            ),
                        }
                })
                .inspect(|item| {
                    selectors.insert(item.name.clone(), selector(item));
                })
                .collect();
            for mut item in documented_items(candidates.into_iter(), &exports.modules, range) {
                item.sort_text = Some(format!("2_{}_{}", item.label, path));
                item.data = Some(serde_json::json!({ "module": path }));
                item.detail = Some(match item.detail {
                    Some(ty) => format!("{ty} — {path}"),
                    None => path.clone(),
                });
                if opened && qualifier.is_empty() {
                    if let Some(edit) = imports::extend_selector(
                        source,
                        &lexed.tokens,
                        previous_end,
                        &path,
                        &selectors[&item.label],
                    ) {
                        item.additional_text_edits = Some(vec![edit]);
                    } else {
                        item.text_edit = Some(replace(range, format!("{path}.{}", item.label)));
                    }
                } else if !opened {
                    item.additional_text_edits = Some(vec![imports::add_selector(
                        source,
                        &lexed.comments,
                        previous_end,
                        declaration,
                        &path,
                        &selectors[&item.label],
                    )]);
                }
                items.push(item);
            }
        }
        Some(items)
    }
}

fn selector(item: &Completion) -> String {
    item.constructor_of.as_ref().map_or_else(
        || item.name.clone(),
        |owner| format!("{owner} ({})", item.name),
    )
}

fn replace(range: Range, new_text: String) -> CompletionTextEdit {
    CompletionTextEdit::Edit(TextEdit::new(range, new_text))
}

pub(super) struct Selection {
    pub owner: Option<String>,
    selected: BTreeSet<(Option<String>, String)>,
    pub type_members: Option<BTreeSet<String>>,
}

impl Selection {
    pub(super) fn at(tokens: &[Token], start: usize, end: usize) -> Option<Self> {
        let [
            Token {
                kind: TokenKind::LeftParen,
                ..
            },
            rest @ ..,
        ] = tokens
        else {
            return None;
        };
        let mut selected = BTreeSet::new();
        let mut owner = None;
        let mut cursor_owner = None;
        let mut type_members = None;
        for (index, token) in rest.iter().enumerate() {
            if token.span.start >= start && cursor_owner.is_none() {
                let previous = &tokens[index];
                if !matches!(previous.kind, TokenKind::LeftParen | TokenKind::Comma) {
                    return None;
                }
                cursor_owner = Some(owner.clone());
            }
            match &token.kind {
                TokenKind::Identifier(name) => {
                    if owner.is_none()
                        && rest
                            .get(index + 1)
                            .is_some_and(|next| next.kind == TokenKind::LeftParen)
                    {
                        if token.span.start == start {
                            type_members = Some(
                                rest[index + 2..]
                                    .iter()
                                    .take_while(|token| token.kind != TokenKind::RightParen)
                                    .filter_map(|token| match &token.kind {
                                        TokenKind::Identifier(name) => Some(name.clone()),
                                        _ => None,
                                    })
                                    .collect(),
                            );
                        }
                        owner = Some(name.clone());
                    } else if token.span.end <= start || token.span.start >= end {
                        selected.insert((owner.clone(), name.clone()));
                    }
                }
                TokenKind::LeftParen if owner.is_some() => {}
                TokenKind::RightParen if owner.is_some() => owner = None,
                TokenKind::RightParen if cursor_owner.is_some() => break,
                TokenKind::RightParen => return None,
                TokenKind::Comma => {}
                _ => return None,
            }
        }
        let owner = match cursor_owner {
            Some(owner) => owner,
            None if matches!(tokens.last()?.kind, TokenKind::Comma | TokenKind::LeftParen) => owner,
            None => return None,
        };
        Some(Self {
            owner,
            selected,
            type_members,
        })
    }
}

fn documented_items(
    items: impl Iterator<Item = Completion>,
    modules: &BTreeMap<PathBuf, SourceModule>,
    range: Range,
) -> Vec<CompletionItem> {
    let mut docs = BTreeMap::new();
    items
        .map(|item| {
            let documentation = item.definition.as_ref().and_then(|definition| {
                let module = modules.get(&definition.module)?;
                docs.entry(module.path.as_path())
                    .or_insert_with(|| aremdoc::FunctionDocs::new(module))
                    .as_ref()?
                    .at(definition.span)
                    .map(Documentation::String)
            });
            let mut item = completion_item(item, range);
            item.documentation = documentation;
            item
        })
        .collect()
}

fn completion_item(item: Completion, range: Range) -> CompletionItem {
    let kind = match item.kind {
        CompletionKind::Value => CompletionItemKind::VARIABLE,
        CompletionKind::Function => CompletionItemKind::FUNCTION,
        CompletionKind::Constructor => CompletionItemKind::CONSTRUCTOR,
        CompletionKind::Type => CompletionItemKind::CLASS,
        CompletionKind::Trait => CompletionItemKind::INTERFACE,
        CompletionKind::Module => CompletionItemKind::MODULE,
        CompletionKind::Method => CompletionItemKind::METHOD,
        CompletionKind::Field => CompletionItemKind::FIELD,
    };
    CompletionItem {
        sort_text: Some(format!(
            "{}_{}",
            u8::from(item.kind == CompletionKind::Module),
            item.name
        )),
        text_edit: Some(CompletionTextEdit::Edit(TextEdit {
            range,
            new_text: item.name.clone(),
        })),
        label: item.name,
        kind: Some(kind),
        detail: item.detail,
        ..CompletionItem::default()
    }
}

fn module_items<'a>(
    modules: &'a [aremc::project::ImportableModule],
    qualifier: &'a [String],
    prefix: &'a str,
    range: Range,
) -> impl Iterator<Item = CompletionItem> + 'a {
    path_items(
        modules.iter().map(|module| module.name.as_slice()),
        qualifier,
        prefix,
        range,
    )
    .into_iter()
}

fn path_items<'a>(
    paths: impl Iterator<Item = &'a [String]>,
    qualifier: &[String],
    prefix: &str,
    range: Range,
) -> Vec<CompletionItem> {
    let names: BTreeSet<_> = paths
        .filter_map(|module| module.strip_prefix(qualifier)?.first())
        .filter(|name| name.starts_with(prefix))
        .collect();
    names
        .into_iter()
        .map(move |name| {
            completion_item(
                Completion {
                    name: name.clone(),
                    kind: CompletionKind::Module,
                    detail: None,
                    definition: None,
                    constructor_of: None,
                },
                range,
            )
        })
        .collect()
}

fn qualifier(mut tokens: &[Token]) -> (Vec<String>, &[Token]) {
    let mut path = Vec::new();
    while let [
        prefix @ ..,
        Token {
            kind: TokenKind::Identifier(part),
            ..
        },
        Token {
            kind: TokenKind::Dot,
            ..
        },
    ] = tokens
    {
        path.push(part.clone());
        tokens = prefix;
    }
    path.reverse();
    (path, tokens)
}

fn identifier_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || matches!(ch, '_' | '\'')
}

fn close_delimiters(source: &mut String) {
    let Ok(tokens) = lex(source) else { return };
    let mut closers = Vec::new();
    for token in tokens {
        match token.kind {
            TokenKind::LeftParen => closers.push(')'),
            TokenKind::LeftBrace => closers.push('}'),
            TokenKind::LeftBracket => closers.push(']'),
            TokenKind::RightParen | TokenKind::RightBrace | TokenKind::RightBracket => {
                if closers.pop() != source[token.span.start..token.span.end].chars().next() {
                    return;
                }
            }
            _ => {}
        }
    }
    source.extend(closers.into_iter().rev());
}
