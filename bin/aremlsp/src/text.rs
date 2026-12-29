use lsp_types::{Position, Range, TextDocumentContentChangeEvent, TextEdit};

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
            return position_in_line(text, line, start, end, offset);
        }
    }
    unreachable!("the final line ends at the end of the text")
}

fn position_in_line(text: &str, line: usize, start: usize, end: usize, offset: usize) -> Position {
    Position::new(
        line as u32,
        text[start..offset.min(end)].encode_utf16().count() as u32,
    )
}

/// Index line starts once for requests that report many locations.
pub struct LineIndex<'a> {
    text: &'a str,
    lines: Vec<(usize, usize)>,
}

impl<'a> LineIndex<'a> {
    pub fn new(text: &'a str) -> Self {
        Self {
            text,
            lines: lines(text).collect(),
        }
    }

    fn position(&self, offset: usize) -> Position {
        let offset = self.text.floor_char_boundary(offset.min(self.text.len()));
        let line = self.lines.partition_point(|&(start, _)| start <= offset) - 1;
        let (start, end) = self.lines[line];
        position_in_line(self.text, line, start, end, offset)
    }

    pub fn range(&self, span: aremc::lexer::Span) -> Range {
        Range::new(
            self.position(span.start),
            self.position(span.end.max(span.start)),
        )
    }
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

pub fn formatting_edit(source: &str, formatted: &str) -> Option<TextEdit> {
    if source == formatted {
        return None;
    }
    // Keep complete unchanged lines outside the edit, including CRLF pairs
    // and line endings at EOF.
    let prefix: usize = source
        .split_inclusive('\n')
        .zip(formatted.split_inclusive('\n'))
        .take_while(|(before, after)| before == after)
        .map(|(line, _)| line.len())
        .sum();
    let before: Vec<_> = source[prefix..].split_inclusive('\n').collect();
    let after: Vec<_> = formatted[prefix..].split_inclusive('\n').collect();
    let suffix: usize = before
        .into_iter()
        .rev()
        .zip(after.into_iter().rev())
        .take_while(|(before, after)| before == after)
        .map(|(line, _)| line.len())
        .sum();
    Some(TextEdit::new(
        range(
            source,
            aremc::lexer::Span {
                start: prefix,
                end: source.len() - suffix,
            },
        ),
        formatted[prefix..formatted.len() - suffix].into(),
    ))
}
