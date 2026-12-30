//! Map rustc JSON diagnostics back to the Arem fragments that produced them.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde::Deserialize;

use crate::diagnostic::Diagnostic;
use crate::executable::RustCheck;
use crate::lexer::{Span, TokenKind, lex};
use crate::project::CheckedProject;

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

#[derive(PartialEq, Eq)]
pub struct MappedLocation<'a> {
    pub path: &'a Path,
    pub span: Span,
    pub label: Option<String>,
}

pub struct MappedDiagnostic<'a> {
    pub message: String,
    pub primary: MappedLocation<'a>,
    pub related: Vec<MappedLocation<'a>>,
    pub help: Option<&'static str>,
}

impl MappedDiagnostic<'_> {
    pub fn render(&self, project: &CheckedProject, code: Option<&RustCode>) -> String {
        let level = code.map_or_else(|| "error".into(), |code| format!("error[{}]", code.code));
        let render = |location: &MappedLocation<'_>, message, level| {
            Diagnostic {
                span: location.span,
                message,
            }
            .render_with_level(
                location.path,
                &project.project.modules[location.path].source,
                level,
            )
        };
        let mut text = render(&self.primary, self.message.clone(), &level);
        for location in &self.related {
            if let Some(label) = &location.label {
                text.push('\n');
                text.push_str(&render(location, label.clone(), "note"));
            }
        }
        if let Some(help) = self.help {
            text.push_str("\nhelp: ");
            text.push_str(help);
        }
        text
    }
}

impl RustSpan {
    fn in_generated_file(&self, generated: &Path) -> bool {
        self.file_name == generated
            || (self.file_name.is_relative() && generated.ends_with(&self.file_name))
    }

    fn origin<'a>(&self, rust: &'a RustCheck, generated: &Path) -> Option<(&'a Path, Span)> {
        if self.in_generated_file(generated)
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

    pub fn map<'a>(
        &self,
        rust: &'a RustCheck,
        project: &CheckedProject,
    ) -> Option<MappedDiagnostic<'a>> {
        let generated = self.generated.as_deref()?;
        let code = self.code.as_ref().map(|code| code.code.as_str());
        let captured_move = code == Some("E0507")
            && self
                .message
                .contains("captured variable in an `Fn` closure");
        let ownership = matches!(
            code,
            Some(
                "E0382"
                    | "E0499"
                    | "E0501"
                    | "E0502"
                    | "E0503"
                    | "E0505"
                    | "E0506"
                    | "E0507"
                    | "E0515"
                    | "E0521"
                    | "E0597"
                    | "E0716"
            )
        );
        let mut names = BTreeMap::new();
        if ownership {
            for (span, _) in self.labeled_spans() {
                if !span.in_generated_file(generated) {
                    continue;
                }
                let Some(generated_name) = rust
                    .code
                    .get(span.byte_start..span.byte_end)
                    .filter(|name| generated_value(name))
                else {
                    continue;
                };
                let Some((path, origin)) = span.origin(rust, generated) else {
                    continue;
                };
                let Some(source) = project
                    .project
                    .modules
                    .get(path)
                    .and_then(|module| module.source.get(origin.start..origin.end))
                else {
                    continue;
                };
                if let Ok(tokens) = lex(source)
                    && let [token] = tokens.as_slice()
                    && let TokenKind::Identifier(name) = &token.kind
                {
                    names.insert(generated_name, name.clone());
                }
            }
        }
        let rewrite = |text: &str| {
            if ownership {
                source_names(text, &names)
            } else {
                text.into()
            }
        };
        let spans = self.labeled_spans();
        let mut locations = spans
            .filter_map(|(span, label)| {
                let (path, span) = span.origin(rust, generated)?;
                Some(MappedLocation {
                    path,
                    span,
                    label: label.map(rewrite),
                })
            })
            .collect::<Vec<_>>();
        let primary_index = if captured_move {
            locations
                .iter()
                .position(|location| {
                    location.label.as_deref() == Some("variable moved due to use in closure")
                })
                .unwrap_or(0)
        } else {
            0
        };
        if locations.is_empty() {
            return None;
        }
        let primary = locations.remove(primary_index);
        let message = if captured_move {
            rewrite(&self.message.replace(
                "a captured variable in an `Fn` closure",
                "a value captured by a reusable function",
            ))
        } else {
            rewrite(&self.message)
        };
        let mut related = Vec::new();
        for mut location in locations {
            if captured_move {
                // The move is already highlighted. Rust's capture and clone
                // suggestions describe the generated closure's machinery.
                if location.label.as_deref() != Some("captured outer variable") {
                    continue;
                }
                location.label = Some("captured here".into());
            }
            if let Some(label) = location.label.as_deref()
                && !label.is_empty()
                && location != primary
                && !related.contains(&location)
            {
                related.push(location);
            }
        }
        Some(MappedDiagnostic {
            message,
            primary,
            related,
            help: captured_move.then_some("If the function should consume its captures, use `fun once` for the consuming stage or pass the owned values together as one tuple."),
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

fn generated_value(name: &str) -> bool {
    name.strip_prefix("__value_").is_some_and(|digits| {
        !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
    })
}

fn source_names(text: &str, names: &BTreeMap<&str, String>) -> String {
    let mut result = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('`') {
        result.push_str(before);
        let Some((quoted, next)) = after.split_once('`') else {
            result.push('`');
            result.push_str(after);
            return result;
        };
        if generated_value(quoted) && !names.contains_key(quoted) {
            result.push_str("this value");
        } else {
            result.push('`');
            result.push_str(names.get(quoted).map_or(quoted, String::as_str));
            result.push('`');
        }
        rest = next;
    }
    result.push_str(rest);
    result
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
