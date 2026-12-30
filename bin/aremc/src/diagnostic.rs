//! Source diagnostics shared by compiler passes and command-line tools.

use std::fmt;
use std::path::Path;

use crate::lexer::Span;
use crate::parser::ParseError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub span: Span,
    pub message: String,
}

impl From<ParseError> for Diagnostic {
    fn from(error: ParseError) -> Self {
        Self {
            span: error.span,
            message: error.message,
        }
    }
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} at bytes {}..{}",
            self.message, self.span.start, self.span.end
        )
    }
}

impl std::error::Error for Diagnostic {}

impl Diagnostic {
    /// Render a span belonging to `source`, using character-based columns.
    pub fn render(&self, path: &Path, source: &str) -> String {
        self.render_with_level(path, source, "error")
    }

    pub fn render_with_level(&self, path: &Path, source: &str, level: &str) -> String {
        let prefix = source.get(..self.span.start).unwrap_or(source);
        let start = prefix.len();
        let line = prefix.bytes().filter(|byte| *byte == b'\n').count() + 1;
        let line_start = prefix.rfind('\n').map_or(0, |index| index + 1);
        let line_end = source[start..]
            .find('\n')
            .map_or(source.len(), |index| start + index);
        let line_text = source[line_start..line_end].trim_end_matches('\r');
        let before = &source[line_start..start];
        let column = before.chars().count() + 1;
        let indentation: usize = before
            .chars()
            .map(|ch| if ch == '\t' { 4 } else { 1 })
            .sum();
        let highlighted = source.get(start..self.span.end.min(line_end)).unwrap_or("");
        let length = highlighted
            .chars()
            .map(|ch| if ch == '\t' { 4 } else { 1 })
            .sum::<usize>()
            .max(1);
        let gutter = " ".repeat(line.to_string().len());
        format!(
            "{}:{line}:{column}: {level}: {}\n{gutter} |\n{line} | {}\n{gutter} | {}{}",
            path.display(),
            self.message,
            line_text.replace('\t', "    "),
            " ".repeat(indentation),
            "^".repeat(length)
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unicode_columns_are_not_byte_offsets() {
        let source = "-- heading\nlet x = \"λ\" + true";
        let start = source.find("true").unwrap();
        let diagnostic = Diagnostic {
            span: Span {
                start,
                end: start + 4,
            },
            message: "type mismatch".into(),
        };
        let rendered = diagnostic.render(Path::new("Example.arem"), source);
        assert!(rendered.starts_with("Example.arem:2:15: error: type mismatch"));
        assert!(rendered.ends_with("              ^^^^"));
    }

    #[test]
    fn eof_and_multiline_spans_have_bounded_underlines() {
        let diagnostic = Diagnostic {
            span: Span { start: 0, end: 5 },
            message: "test".into(),
        };
        assert!(
            diagnostic
                .render(Path::new("x.arem"), "ab\ncd")
                .ends_with("^^")
        );
        let diagnostic = Diagnostic {
            span: Span { start: 0, end: 0 },
            message: "test".into(),
        };
        assert!(diagnostic.render(Path::new("x.arem"), "").ends_with('^'));
    }
}
