mod completion;
mod diagnostics;
mod text;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use aremc::lexer::Span;
use aremc::project::CheckedProject;
use lsp_server::{Connection, ErrorCode, Message, Notification, Request, Response};
use lsp_types::notification::{self, Notification as _};
use lsp_types::request::{self, Request as _};
use lsp_types::{
    CompletionOptions, GotoDefinitionParams, Hover, HoverContents, HoverParams, Location,
    MarkupContent, MarkupKind, PositionEncodingKind, ServerCapabilities,
    TextDocumentPositionParams, TextDocumentSyncCapability, TextDocumentSyncKind,
    TextDocumentSyncOptions, Uri,
};
use serde_json::json;
use url::Url;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("aremlsp: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<()> {
    let (connection, io) = Connection::stdio();
    connection.initialize(serde_json::to_value(ServerCapabilities {
        position_encoding: Some(PositionEncodingKind::UTF16),
        text_document_sync: Some(TextDocumentSyncCapability::Options(
            TextDocumentSyncOptions {
                open_close: Some(true),
                change: Some(TextDocumentSyncKind::INCREMENTAL),
                save: Some(lsp_types::TextDocumentSyncSaveOptions::Supported(true)),
                ..TextDocumentSyncOptions::default()
            },
        )),
        hover_provider: Some(lsp_types::HoverProviderCapability::Simple(true)),
        definition_provider: Some(lsp_types::OneOf::Left(true)),
        completion_provider: Some(CompletionOptions {
            trigger_characters: Some(vec![".".into()]),
            ..CompletionOptions::default()
        }),
        ..ServerCapabilities::default()
    })?)?;
    let mut server = Server::default();
    let (jobs, results, worker) = diagnostics::worker()?;
    let mut revision = 0;
    loop {
        let message = crossbeam_channel::select! {
            recv(results) -> result => {
                let (checked_revision, diagnostics) = result?;
                if checked_revision == revision {
                    for diagnostics in server.publish(diagnostics) {
                        connection.sender.send(Notification::new(
                            notification::PublishDiagnostics::METHOD.into(), diagnostics,
                        ).into())?;
                    }
                }
                continue;
            }
            recv(connection.receiver) -> message => message,
        };
        let Ok(message) = message else { break };
        match message {
            Message::Request(request) => {
                if connection.handle_shutdown(&request)? {
                    break;
                }
                connection.sender.send(server.request(request).into())?;
            }
            Message::Notification(note) if note.method == notification::Exit::METHOD => {
                return Err("exit received before shutdown".into());
            }
            Message::Notification(note) => {
                if server.notification(note) {
                    revision += 1;
                    jobs.send(server.check(revision))?;
                }
            }
            Message::Response(_) => {}
        }
    }
    drop(jobs);
    drop(results);
    drop(connection);
    io.join()?;
    worker.join().map_err(|_| "Rust check worker panicked")?;
    Ok(())
}

struct Document {
    path: PathBuf,
    text: String,
    version: i32,
}

#[derive(Default)]
struct Server {
    documents: BTreeMap<String, Document>,
    checked: BTreeMap<String, Arc<CheckedProject>>,
    published: BTreeSet<String>,
}

impl Server {
    fn notification(&mut self, note: Notification) -> bool {
        match note.method.as_str() {
            notification::DidOpenTextDocument::METHOD => {
                let Ok(params) =
                    serde_json::from_value::<lsp_types::DidOpenTextDocumentParams>(note.params)
                else {
                    return false;
                };
                let document = params.text_document;
                let Some(path) = document_path(&document.uri) else {
                    return false;
                };
                if path.extension().is_none_or(|extension| extension != "arem") {
                    return false;
                }
                self.documents.insert(
                    document.uri.as_str().to_owned(),
                    Document {
                        path,
                        text: document.text,
                        version: document.version,
                    },
                );
                true
            }
            notification::DidChangeTextDocument::METHOD => {
                let Ok(params) =
                    serde_json::from_value::<lsp_types::DidChangeTextDocumentParams>(note.params)
                else {
                    return false;
                };
                let Some(document) = self.documents.get_mut(params.text_document.uri.as_str())
                else {
                    return false;
                };
                if params.text_document.version <= document.version {
                    return false;
                }
                let Some(text) = text::edited(&document.text, params.content_changes) else {
                    return false;
                };
                document.text = text;
                document.version = params.text_document.version;
                true
            }
            notification::DidSaveTextDocument::METHOD => {
                let Ok(params) =
                    serde_json::from_value::<lsp_types::DidSaveTextDocumentParams>(note.params)
                else {
                    return false;
                };
                let Some(document) = self.documents.get_mut(params.text_document.uri.as_str())
                else {
                    return false;
                };
                if let Some(text) = params.text {
                    document.text = text;
                }
                true
            }
            notification::DidCloseTextDocument::METHOD => {
                let Ok(params) =
                    serde_json::from_value::<lsp_types::DidCloseTextDocumentParams>(note.params)
                else {
                    return false;
                };
                self.documents
                    .remove(params.text_document.uri.as_str())
                    .is_some()
            }
            _ => false,
        }
    }

    fn overlays(&self) -> BTreeMap<PathBuf, String> {
        self.documents
            .values()
            .map(|document| (document.path.clone(), document.text.clone()))
            .collect()
    }

    fn request(&self, request: Request) -> Response {
        let response = match request.method.as_str() {
            request::HoverRequest::METHOD => serde_json::from_value::<HoverParams>(request.params)
                .map(|params| json!(self.hover(params.text_document_position_params))),
            request::GotoDefinition::METHOD => {
                serde_json::from_value::<GotoDefinitionParams>(request.params)
                    .map(|params| json!(self.definition(params.text_document_position_params)))
            }
            request::Completion::METHOD => {
                serde_json::from_value::<lsp_types::CompletionParams>(request.params)
                    .map(|params| json!(self.complete(params.text_document_position)))
            }
            _ => {
                return Response::new_err(
                    request.id,
                    ErrorCode::MethodNotFound as i32,
                    request.method,
                );
            }
        };
        match response {
            Ok(value) => Response::new_ok(request.id, value),
            Err(error) => Response::new_err(
                request.id,
                ErrorCode::InvalidParams as i32,
                error.to_string(),
            ),
        }
    }

    fn query(&self, params: TextDocumentPositionParams) -> Option<(&CheckedProject, usize)> {
        let checked = self.checked.get(params.text_document.uri.as_str())?;
        let source = &checked.project.modules[&checked.project.entry].source;
        let offset = text::offset_at(source, params.position)?;
        Some((checked, offset))
    }

    fn hover(&self, params: TextDocumentPositionParams) -> Option<Hover> {
        let (checked, offset) = self.query(params)?;
        let entry = checked.entry();
        let (span, ty) = at(
            entry.expression_types.iter().chain(&entry.binding_types),
            offset,
        )?;
        let mut value = entry
            .bindings
            .iter()
            .find(|binding| binding.span == *span)
            .map_or_else(|| ty.to_string(), ToString::to_string);
        let source = &checked.project.modules[&checked.project.entry].source;
        let target = at(entry.references.iter().chain(&entry.trait_methods), offset)
            .map(|(_, target)| target)
            .or_else(|| {
                let (_, method) = at(entry.generic_trait_methods.iter(), offset)?;
                entry
                    .trait_method_locations
                    .get(&method.trait_name)?
                    .get(&method.method)
            });
        let (module, declaration) = target.map_or((&checked.project.entry, *span), |target| {
            (&target.module, target.span)
        });
        if let Some(docs) = checked
            .project
            .modules
            .get(module)
            .and_then(aremdoc::FunctionDocs::new)
            .and_then(|docs| docs.at(declaration))
        {
            value.push_str("\n\n");
            value.push_str(&docs);
        }
        Some(Hover {
            contents: HoverContents::Markup(MarkupContent {
                kind: MarkupKind::PlainText,
                value,
            }),
            range: Some(text::range(source, *span)),
        })
    }

    fn definition(&self, params: TextDocumentPositionParams) -> Option<Location> {
        let (checked, offset) = self.query(params)?;
        let entry = checked.entry();
        let (_, target) = at(entry.references.iter().chain(&entry.trait_methods), offset)?;
        let source = &checked.project.modules.get(&target.module)?.source;
        Some(Location::new(
            self.uri(&target.module)?,
            text::range(source, target.span),
        ))
    }

    fn uri(&self, path: &Path) -> Option<Uri> {
        self.documents
            .iter()
            .find(|(_, document)| document.path == path)
            .and_then(|(uri, _)| uri.parse().ok())
            .or_else(|| Url::from_file_path(path).ok()?.as_str().parse().ok())
    }
}

fn document_path(uri: &Uri) -> Option<PathBuf> {
    let path = Url::parse(uri.as_str()).ok()?.to_file_path().ok()?;
    // New unsaved files have no canonical file yet. Canonicalize their parent
    // so imports and editor overlays still use the same path.
    fs::canonicalize(&path).ok().or_else(|| {
        Some(
            fs::canonicalize(path.parent()?)
                .ok()?
                .join(path.file_name()?),
        )
    })
}

fn at<'a, T>(
    spans: impl Iterator<Item = (&'a Span, &'a T)>,
    offset: usize,
) -> Option<(&'a Span, &'a T)> {
    spans
        .filter(|(span, _)| span.start <= offset && offset < span.end)
        .min_by_key(|(span, _)| span.end - span.start)
}
