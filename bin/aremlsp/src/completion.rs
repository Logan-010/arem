use aremc::infer::{COMPLETION_PROBE, CompletionKind};
use aremc::lexer::{Span, TokenKind, lex};
use lsp_types::{
    CompletionItem, CompletionItemKind, CompletionTextEdit, TextDocumentPositionParams, TextEdit,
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
        let mut overlays = self.overlays();
        let project = aremgo::DocumentProject::load(&document.path).ok()?;
        let mut probe_text = source.clone();
        probe_text.replace_range(start..end, COMPLETION_PROBE);
        let probe = Span {
            start,
            end: start + COMPLETION_PROBE.len(),
        };
        overlays.insert(document.path.clone(), probe_text.clone());
        let items = project
            .complete(&overlays, probe)
            .or_else(|_| {
                // Broken syntax after the cursor need not prevent completing the
                // current expression when it can be parsed up to the probe.
                probe_text.truncate(probe.end);
                close_delimiters(&mut probe_text);
                overlays.insert(document.path.clone(), probe_text);
                project.complete(&overlays, probe)
            })
            .unwrap_or_default();
        Some(
            items
                .into_iter()
                .filter(|item| item.name.starts_with(prefix))
                .map(|item| {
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
                        text_edit: Some(CompletionTextEdit::Edit(TextEdit {
                            range,
                            new_text: item.name.clone(),
                        })),
                        label: item.name,
                        kind: Some(kind),
                        detail: item.detail,
                        ..CompletionItem::default()
                    }
                })
                .collect(),
        )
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
