//! Map rustc JSON diagnostics back to the Arem fragments that produced them.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde::Deserialize;

use crate::executable::RustCheck;
use crate::lexer::Span;

#[derive(Deserialize)]
pub struct RustDiagnostic {
    pub message: String,
    pub level: String,
    pub code: Option<RustCode>,
    pub rendered: Option<String>,
    spans: Vec<RustSpan>,
    children: Vec<RustChild>,
    #[serde(skip)]
    generated: Option<PathBuf>,
}

#[derive(Deserialize)]
pub struct RustCode {
    pub code: String,
}

#[derive(Deserialize)]
struct RustSpan {
    file_name: PathBuf,
    byte_start: usize,
    byte_end: usize,
    is_primary: bool,
    label: Option<String>,
    expansion: Option<Box<RustExpansion>>,
}

#[derive(Deserialize)]
struct RustExpansion {
    span: RustSpan,
}

#[derive(Deserialize)]
struct RustChild {
    message: String,
    spans: Vec<RustSpan>,
}

#[derive(PartialEq, Eq)]
pub struct SourceLocation<'a> {
    pub path: &'a Path,
    pub span: Span,
    pub label: Option<&'a str>,
}

impl RustSpan {
    fn origin<'a>(&self, rust: &'a RustCheck, generated: &Path) -> Option<(&'a Path, Span)> {
        if (self.file_name == generated
            || Some(self.file_name.as_os_str()) == generated.file_name())
            && let Some(origin) = rust
                .origins
                .iter()
                .filter(|(range, _, _)| range.contains(&self.byte_start))
                .min_by_key(|(range, _, _)| (range.end < self.byte_end, range.len()))
        {
            return Some((&origin.1, origin.2));
        }
        self.expansion.as_ref()?.span.origin(rust, generated)
    }
}

impl RustDiagnostic {
    pub fn from_json(value: serde_json::Value, generated: Option<&Path>) -> Option<Self> {
        let mut diagnostic: Self = serde_json::from_value(value).ok()?;
        diagnostic.generated = generated.map(Path::to_owned);
        Some(diagnostic)
    }

    pub fn has_spans(&self) -> bool {
        !self.spans.is_empty() || self.children.iter().any(|child| !child.spans.is_empty())
    }

    pub fn origin<'a>(&self, rust: &'a RustCheck) -> Option<(&'a Path, Span)> {
        let generated = self.generated.as_deref()?;
        self.labeled_spans()
            .find_map(|(span, _)| span.origin(rust, generated))
    }

    /// The first location is the primary highlight; the rest explain it.
    pub fn locations<'a>(
        &'a self,
        rust: &'a RustCheck,
    ) -> impl Iterator<Item = SourceLocation<'a>> {
        self.labeled_spans().filter_map(|(span, label)| {
            let (path, span) = span.origin(rust, self.generated.as_deref()?)?;
            Some(SourceLocation { path, span, label })
        })
    }

    fn labeled_spans(&self) -> impl Iterator<Item = (&RustSpan, Option<&str>)> {
        self.spans
            .iter()
            .filter(|span| span.is_primary)
            .chain(self.spans.iter().filter(|span| !span.is_primary))
            .map(|span| (span, span.label.as_deref()))
            .chain(self.children.iter().flat_map(|child| {
                child
                    .spans
                    .iter()
                    .map(|span| (span, span.label.as_deref().or(Some(child.message.as_str()))))
            }))
    }
}

/// Check a self-contained generated crate without linking or running it.
pub fn run_rustc(source: &Path) -> std::io::Result<Output> {
    Command::new(std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()))
        .current_dir(source.parent().expect("generated Rust directory"))
        .args([
            "--edition=2024",
            "--crate-type=lib",
            "--emit=metadata",
            "--error-format=json",
        ])
        .arg(source.file_name().expect("generated Rust filename"))
        .output()
}
