use super::{CheckedProject, Generator, Path, PathBuf, Span};
use std::ops::Range;

pub type RustOrigins = Vec<(Range<usize>, PathBuf, Span)>;

/// Temporary comments travel with Rust fragments through specialization,
/// reordering, and duplication. Strip them before handing Rust to callers.
pub(super) struct OriginMarkers {
    prefix: String,
    spans: Vec<(PathBuf, Span)>,
}

impl OriginMarkers {
    pub(super) fn new(checked: &CheckedProject) -> Self {
        // NULs are escaped in generated literals. Reserve a prefix absent from
        // the inputs as well, including text copied into foreign Rust syntax.
        let mut prefix = "/*\0".to_owned();
        while checked
            .project
            .modules
            .values()
            .any(|module| module.source.contains(&prefix))
        {
            prefix.push('\0');
        }
        prefix.push(':');
        Self {
            prefix,
            spans: Vec::new(),
        }
    }

    pub(super) fn finish(self, mut marked: &str) -> (String, RustOrigins) {
        let mut code = String::new();
        let mut origins = Vec::new();
        let mut open = Vec::new();
        while let Some((before, after)) = marked.split_once(&self.prefix) {
            code.push_str(before);
            let (marker, rest) = after.split_once("*/").expect("closed source marker");
            if marker.is_empty() {
                let (start, id): (usize, usize) = open.pop().expect("matching source marker");
                let (path, span) = &self.spans[id];
                origins.push((start..code.len(), path.clone(), *span));
            } else {
                open.push((code.len(), marker.parse().expect("source marker index")));
            }
            marked = rest;
        }
        assert!(open.is_empty(), "unclosed source range");
        code.push_str(marked);
        (code, origins)
    }
}

impl Generator<'_> {
    pub(super) fn mark(&mut self, path: &Path, span: Span, code: String) -> String {
        if let Some(markers) = &mut self.origins {
            let id = markers.spans.len();
            markers.spans.push((path.to_owned(), span));
            let prefix = &markers.prefix;
            format!("{prefix}{id}*/{code}{prefix}*/")
        } else {
            code
        }
    }

    pub(super) fn mark_tail(&mut self, path: &Path, span: Span, output: &mut String, start: usize) {
        if self.origins.is_some() && start < output.len() {
            let tail = output.split_off(start);
            output.push_str(&self.mark(path, span, tail));
        }
    }
}
