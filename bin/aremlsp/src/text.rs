use lsp_types::{Position, Range, TextDocumentContentChangeEvent};

fn lines(text: &str) -> impl Iterator<Item = (usize, usize)> {
    let mut next = Some(0);
    std::iter::from_fn(move || {
        let start = next?;
        let end = text[start..]
            .find(['\n', '\r'])
            .map_or(text.len(), |offset| start + offset);
        next = if end == text.len() {
            None
        } else {
            Some(
                end + if text[end..].starts_with("\r\n") {
                    2
                } else {
                    1
                },
            )
        };
        Some((start, end))
    })
}

pub fn offset_at(text: &str, position: Position) -> Option<usize> {
    let (start, end) = lines(text).nth(position.line as usize)?;
    let mut column = 0;
    for (offset, ch) in text[start..end].char_indices() {
        if column == position.character {
            return Some(start + offset);
        }
        column += ch.len_utf16() as u32;
        if column > position.character {
            return None;
        }
    }
    Some(end)
}

fn position_at(text: &str, offset: usize) -> Position {
    let offset = text.floor_char_boundary(offset.min(text.len()));
    for (line, (start, end)) in lines(text).enumerate() {
        if offset <= end || text[end..].starts_with("\r\n") && offset == end + 1 {
            let column = text[start..offset.min(end)].encode_utf16().count();
            return Position::new(line as u32, column as u32);
        }
    }
    unreachable!("the final line ends at the end of the text")
}

pub fn range(text: &str, span: aremc::lexer::Span) -> Range {
    Range::new(
        position_at(text, span.start),
        position_at(text, span.end.max(span.start)),
    )
}

pub fn edited(text: &str, changes: Vec<TextDocumentContentChangeEvent>) -> Option<String> {
    let mut text = text.to_owned();
    for change in changes {
        if let Some(range) = change.range {
            let start = offset_at(&text, range.start)?;
            let end = offset_at(&text, range.end)?;
            if start > end {
                return None;
            }
            text.replace_range(start..end, &change.text);
        } else {
            text = change.text;
        }
    }
    Some(text)
}
