use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use aremc::infer::{COMPLETION_PROBE, Completion, CompletionKind, CompletionSite};
use aremc::lexer::{Comment, CommentKind, Span, Token, TokenKind, lex, lex_with_comments};
use aremc::project::SourceModule;
use lsp_types::{
    CompletionItem, CompletionItemKind, CompletionTextEdit, Documentation, Range,
    TextDocumentPositionParams, TextEdit,
};

use crate::{Server, text};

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
            if token.kind == TokenKind::Open {
                let modules = project.importable_modules(&overlays);
                return Some(module_items(&modules, &qualifier, prefix, range).collect());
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
        if scope.site != CompletionSite::Value {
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
            for mut item in documented_items(
                exports
                    .items
                    .into_iter()
                    .filter(|item| !in_scope.contains(&item.name)),
                &exports.modules,
                range,
            ) {
                item.sort_text = Some(format!("2_{}_{}", item.label, path));
                item.detail = Some(match item.detail {
                    Some(ty) => format!("{ty} — {path}"),
                    None => path.clone(),
                });
                if opened && qualifier.is_empty() {
                    item.text_edit = Some(CompletionTextEdit::Edit(TextEdit {
                        range,
                        new_text: format!("{path}.{}", item.label),
                    }));
                } else if !opened {
                    item.additional_text_edits = Some(vec![import_edit(
                        source,
                        &lexed.comments,
                        previous_end,
                        declaration,
                        &path,
                        &item.label,
                    )]);
                }
                items.push(item);
            }
        }
        Some(items)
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
    let names: BTreeSet<_> = modules
        .iter()
        .filter_map(|module| module.name.strip_prefix(qualifier)?.first())
        .filter(|name| name.starts_with(prefix))
        .collect();
    names.into_iter().map(move |name| {
        completion_item(
            Completion {
                name: name.clone(),
                kind: CompletionKind::Module,
                detail: None,
                definition: None,
            },
            range,
        )
    })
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

fn import_edit(
    source: &str,
    comments: &[Comment],
    previous_end: usize,
    declaration: usize,
    path: &str,
    name: &str,
) -> TextEdit {
    let newline = if source.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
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
    TextEdit {
        range: text::range(
            source,
            Span {
                start: offset,
                end: offset,
            },
        ),
        new_text: format!("{leading}open {path} ({name}){newline}"),
    }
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
