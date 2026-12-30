use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread::JoinHandle;

use aremc::executable::emit_mapped_rust_check;
use aremc::project::{CheckedProject, ProjectError};
use aremgo::{DocumentProject, RustWorkspace};
use crossbeam_channel::{Receiver, Sender};
use lsp_types::{
    Diagnostic, DiagnosticRelatedInformation, DiagnosticSeverity, Location, NumberOrString,
    PublishDiagnosticsParams, Range,
};
use url::Url;

use crate::{Server, text};

type Results = (u64, Diagnostics);
type Worker = (Sender<Check>, Receiver<Results>, JoinHandle<()>);

pub(super) struct Diagnostics {
    related_diagnostics: bool,
    uris: BTreeMap<PathBuf, String>,
    entries: BTreeMap<String, Vec<Diagnostic>>,
}

pub(super) struct Check {
    revision: u64,
    docs: Vec<(String, DocumentProject, Arc<CheckedProject>)>,
    diagnostics: Diagnostics,
}

pub(super) fn worker() -> std::io::Result<Worker> {
    let (jobs, incoming) = crossbeam_channel::unbounded::<Check>();
    let (finished, results) = crossbeam_channel::unbounded();
    let worker = std::thread::Builder::new()
        .name("rust-check".into())
        .spawn(move || {
            let mut workspace = RustWorkspace::default();
            while let Ok(mut job) = incoming.recv() {
                // Keep only the newest queued editor snapshot.
                while let Ok(newer) = incoming.try_recv() {
                    job = newer;
                }
                for (uri, project, checked) in &job.docs {
                    job.diagnostics
                        .add_from_rust(&mut workspace, uri, project, checked);
                    if !incoming.is_empty() {
                        break;
                    }
                }
                if finished.send((job.revision, job.diagnostics)).is_err() {
                    break;
                }
            }
        })?;
    Ok((jobs, results, worker))
}

impl Server {
    pub(super) fn check(&mut self, revision: u64) -> Check {
        let overlays = self.overlays();
        let mut job = Check {
            revision,
            docs: Vec::new(),
            diagnostics: Diagnostics {
                related_diagnostics: self.related_diagnostics,
                uris: self
                    .documents
                    .iter()
                    .map(|(uri, doc)| (doc.path.clone(), uri.clone()))
                    .collect(),
                entries: self
                    .documents
                    .keys()
                    .cloned()
                    .map(|uri| (uri, Vec::new()))
                    .collect(),
            },
        };
        self.checked.clear();
        for (uri, document) in &self.documents {
            if let Some(module) = self
                .bundled_sources
                .get()
                .and_then(|root| document.path.strip_prefix(root.path()).ok())
                .and_then(aremc::stdlib::by_path)
            {
                if document.text == module.source
                    && let Ok(checked) = aremc::project::check_bundled(
                        &module
                            .name
                            .iter()
                            .map(|name| (*name).into())
                            .collect::<Vec<_>>(),
                    )
                {
                    self.checked.insert(uri.clone(), Arc::new(checked));
                }
                continue;
            }
            match DocumentProject::load(&document.path)
                .and_then(|project| project.check(&overlays).map(|checked| (project, checked)))
            {
                Ok((project, checked)) => {
                    let checked = Arc::new(checked);
                    self.checked.insert(uri.clone(), Arc::clone(&checked));
                    job.docs.push((uri.clone(), project, checked));
                }
                Err(error) => job.diagnostics.add_project_error(uri, error),
            }
        }
        job
    }

    pub(super) fn publish(&mut self, diagnostics: Diagnostics) -> Vec<PublishDiagnosticsParams> {
        let mut diagnostics = diagnostics.entries;
        let published = diagnostics.keys().cloned().collect();
        for uri in self.published.difference(&published) {
            diagnostics.insert(uri.clone(), Vec::new());
        }
        self.published = published;
        diagnostics
            .into_iter()
            .map(|(uri, diagnostics)| {
                let version = self.documents.get(&uri).map(|document| document.version);
                PublishDiagnosticsParams::new(
                    uri.parse().expect("validated URI"),
                    diagnostics,
                    version,
                )
            })
            .collect()
    }
}

impl Diagnostics {
    fn file_uri(&self, path: &Path) -> Option<String> {
        self.uris
            .get(path)
            .cloned()
            .or_else(|| Url::from_file_path(path).ok().map(Into::into))
    }

    fn add(
        &mut self,
        uri: String,
        source: &str,
        range: Range,
        message: String,
        code: Option<String>,
        related_information: Vec<DiagnosticRelatedInformation>,
    ) {
        let diagnostic = Diagnostic {
            range,
            severity: Some(DiagnosticSeverity::ERROR),
            source: Some(source.into()),
            code: code.map(NumberOrString::String),
            related_information: (!related_information.is_empty()).then_some(related_information),
            message,
            ..Diagnostic::default()
        };
        let list = self.entries.entry(uri).or_default();
        if !list.contains(&diagnostic) {
            list.push(diagnostic);
        }
    }

    fn add_project_error(&mut self, fallback: &str, error: ProjectError) {
        let (uri, range, message) = if let Some(uri) = self.file_uri(&error.path) {
            let range = error
                .source
                .as_deref()
                .map_or_else(Range::default, |source| {
                    text::range(source, error.diagnostic.span)
                });
            (uri, range, error.diagnostic.message)
        } else {
            (fallback.to_owned(), Range::default(), error.to_string())
        };
        self.add(uri, "aremc", range, message, None, Vec::new());
    }

    fn add_from_rust(
        &mut self,
        workspace: &mut RustWorkspace,
        fallback: &str,
        project: &DocumentProject,
        checked: &CheckedProject,
    ) {
        let rust = match emit_mapped_rust_check(checked) {
            Ok(rust) => rust,
            Err(error) => {
                self.add_project_error(fallback, error);
                return;
            }
        };
        match workspace.check(project, &rust) {
            Ok(diagnostics) => {
                for diagnostic in diagnostics {
                    let code = diagnostic.code.as_ref().map(|code| code.code.clone());
                    let Some(mapped) = diagnostic.map(&rust, checked) else {
                        self.add(
                            fallback.to_owned(),
                            "rustc",
                            Range::default(),
                            diagnostic.message,
                            code,
                            Vec::new(),
                        );
                        continue;
                    };
                    let locate = |location: &aremc::rust_diagnostics::MappedLocation<'_>| {
                        let source = &checked.project.modules.get(location.path)?.source;
                        Some((
                            self.file_uri(location.path)?,
                            text::range(source, location.span),
                        ))
                    };
                    let (uri, range) = locate(&mapped.primary)
                        .unwrap_or_else(|| (fallback.to_owned(), Range::default()));
                    let mut related = Vec::new();
                    if self.related_diagnostics {
                        for location in mapped.related {
                            let Some((uri, range)) = locate(&location) else {
                                continue;
                            };
                            let (Ok(uri), Some(message)) = (uri.parse(), location.label) else {
                                continue;
                            };
                            related.push(DiagnosticRelatedInformation {
                                location: Location { uri, range },
                                message,
                            });
                        }
                    }
                    let mut message = mapped.message;
                    if let Some(help) = mapped.help {
                        message.push_str("\n\n");
                        message.push_str(help);
                    }
                    self.add(uri, "rustc", range, message, code, related);
                }
            }
            Err(error) => self.add(
                fallback.to_owned(),
                "Rust check",
                Range::default(),
                error.to_string(),
                None,
                Vec::new(),
            ),
        }
    }
}
