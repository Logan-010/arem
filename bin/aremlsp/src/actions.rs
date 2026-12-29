use aremc::lexer::{TokenKind, lex_with_comments};
use lsp_types::{
    CodeAction, CodeActionKind, CodeActionParams, CompletionTextEdit, Diagnostic, DocumentChanges,
    OneOf, OptionalVersionedTextDocumentIdentifier, TextDocumentEdit, TextDocumentPositionParams,
    TextEdit, Uri, WorkspaceEdit,
};

use crate::{Document, Server, imports, text};

impl Server {
    pub(super) fn code_actions(&self, params: CodeActionParams) -> Vec<CodeAction> {
        let uri = params.text_document.uri;
        let Some(document) = self.documents.get(uri.as_str()) else {
            return Vec::new();
        };
        let permits = |kind: &CodeActionKind| {
            params.context.only.as_ref().is_none_or(|only| {
                only.iter().any(|parent| {
                    kind == parent
                        || kind
                            .as_str()
                            .strip_prefix(parent.as_str())
                            .is_some_and(|suffix| suffix.starts_with('.'))
                })
            })
        };
        let mut actions = Vec::new();
        if params.context.only.is_some()
            && permits(&CodeActionKind::SOURCE_ORGANIZE_IMPORTS)
            && let Some(edits) = imports::organize(&document.text)
            && !edits.is_empty()
        {
            actions.push(self.action(
                "Organize import selectors".into(),
                CodeActionKind::SOURCE_ORGANIZE_IMPORTS,
                &uri,
                document,
                edits,
                None,
            ));
        }
        if !permits(&CodeActionKind::QUICKFIX) {
            return actions;
        }
        let candidates: Vec<_> = params
            .context
            .diagnostics
            .into_iter()
            .filter(|diagnostic| {
                diagnostic.source.as_deref() == Some("aremc")
                    && diagnostic.range.start <= params.range.end
                    && params.range.start <= diagnostic.range.end
                    && (unresolved(&diagnostic.message).is_some()
                        || missing_module(&diagnostic.message))
            })
            .collect();
        if candidates.is_empty() {
            return actions;
        }

        // Clients can send diagnostics from an older buffer. Only offer a
        // quick fix for the current compiler diagnostic at the same location.
        let project = aremgo::DocumentProject::for_completion(&document.path);
        let overlays = self.overlays();
        let Err(error) = project.check(&overlays) else {
            return actions;
        };
        if error.path != document.path {
            return actions;
        }
        let range = text::range(&document.text, error.diagnostic.span);
        let Some(diagnostic) = candidates.into_iter().find(|diagnostic| {
            diagnostic.range == range && diagnostic.message == error.diagnostic.message
        }) else {
            return actions;
        };

        let mut fixes = if let Some(name) = unresolved(&diagnostic.message) {
            let name = name.rsplit('.').next().unwrap_or(name);
            self.complete(TextDocumentPositionParams::new(
                lsp_types::TextDocumentIdentifier::new(uri.clone()),
                diagnostic.range.end,
            ))
            .into_iter()
            .flatten()
            .filter(|item| item.label == name)
            .filter_map(|item| {
                let module = item.data.as_ref()?.get("module")?.as_str()?;
                let mut edits = item.additional_text_edits.unwrap_or_default();
                let title = if edits.is_empty() {
                    let CompletionTextEdit::Edit(edit) = item.text_edit? else {
                        return None;
                    };
                    if edit.new_text == name {
                        return None;
                    }
                    let title = format!("Use `{}`", edit.new_text);
                    edits.push(edit);
                    title
                } else {
                    format!("Import `{name}` from `{module}`")
                };
                Some(self.action(
                    title,
                    CodeActionKind::QUICKFIX,
                    &uri,
                    document,
                    edits,
                    Some(&diagnostic),
                ))
            })
            .collect()
        } else {
            self.module_fixes(&uri, document, &project, &overlays, &diagnostic)
        };
        if let [fix] = fixes.as_mut_slice() {
            fix.is_preferred = Some(true);
        }
        actions.extend(fixes);
        actions
    }

    fn module_fixes(
        &self,
        uri: &Uri,
        document: &Document,
        project: &aremgo::DocumentProject,
        overlays: &std::collections::BTreeMap<std::path::PathBuf, String>,
        diagnostic: &Diagnostic,
    ) -> Vec<CodeAction> {
        let Ok(lexed) = lex_with_comments(&document.text) else {
            return Vec::new();
        };
        let Some(start) = text::offset_at(&document.text, diagnostic.range.start) else {
            return Vec::new();
        };
        let index = lexed
            .tokens
            .partition_point(|token| token.span.start < start);
        let Some(open) = imports::directive(&lexed.tokens[index..]) else {
            return Vec::new();
        };
        let segments: Vec<_> = lexed.tokens[index..]
            .iter()
            .take_while(|token| token.span.end <= open.path_span.end)
            .filter(|token| matches!(token.kind, TokenKind::Identifier(_)))
            .collect();
        project
            .importable_modules(overlays)
            .into_iter()
            .filter_map(|module| {
                if module.name.len() != open.path.len() {
                    return None;
                }
                let mut differences = open
                    .path
                    .iter()
                    .zip(&module.name)
                    .enumerate()
                    .filter(|(_, (before, after))| before != after);
                let (index, (before, after)) = differences.next()?;
                if differences.next().is_some() || !near_miss(before, after) {
                    return None;
                }
                let span = segments.get(index)?.span;
                let mut updated = document.text.clone();
                updated.replace_range(span.start..span.end, after);
                let mut overlays = overlays.clone();
                overlays.insert(document.path.clone(), updated);
                if project.check(&overlays).is_err_and(|error| {
                    error.path != document.path || error.diagnostic.span.start <= start
                }) {
                    return None;
                }
                Some(self.action(
                    format!("Use module `{}`", module.name.join(".")),
                    CodeActionKind::QUICKFIX,
                    uri,
                    document,
                    vec![TextEdit::new(
                        text::range(&document.text, span),
                        after.clone(),
                    )],
                    Some(diagnostic),
                ))
            })
            .collect()
    }

    fn action(
        &self,
        title: String,
        kind: CodeActionKind,
        uri: &Uri,
        document: &Document,
        edits: Vec<TextEdit>,
        diagnostic: Option<&Diagnostic>,
    ) -> CodeAction {
        let edit = if self.versioned_edits {
            WorkspaceEdit {
                document_changes: Some(DocumentChanges::Edits(vec![TextDocumentEdit {
                    text_document: OptionalVersionedTextDocumentIdentifier {
                        uri: uri.clone(),
                        version: Some(document.version),
                    },
                    edits: edits.into_iter().map(OneOf::Left).collect(),
                }])),
                ..WorkspaceEdit::default()
            }
        } else {
            WorkspaceEdit {
                changes: Some([(uri.clone(), edits)].into_iter().collect()),
                ..WorkspaceEdit::default()
            }
        };
        CodeAction {
            title,
            kind: Some(kind),
            diagnostics: diagnostic.map(|diagnostic| vec![diagnostic.clone()]),
            edit: Some(edit),
            ..CodeAction::default()
        }
    }
}

fn unresolved(message: &str) -> Option<&str> {
    message
        .strip_prefix("unbound value `")
        .or_else(|| message.strip_prefix("unknown type `"))
        .or_else(|| message.strip_prefix("unknown trait bound `"))?
        .strip_suffix('`')
}

fn missing_module(message: &str) -> bool {
    message.starts_with("cannot load module `")
        || message.starts_with("unknown ") && message.contains(" module `")
}

// A single changed, inserted, deleted, or transposed character in one segment.
fn near_miss(before: &str, after: &str) -> bool {
    let a = before.as_bytes();
    let b = after.as_bytes();
    let first = a.iter().zip(b).take_while(|(a, b)| a == b).count();
    let (a, b) = (&a[first..], &b[first..]);
    match (a, b) {
        ([_, rest @ ..], _) if rest == b => true,
        (_, [_, rest @ ..]) if rest == a => true,
        ([_, rest @ ..], [_, other @ ..]) if rest == other => true,
        ([x, y, rest @ ..], [p, q, other @ ..]) => x == q && y == p && rest == other,
        _ => false,
    }
}
