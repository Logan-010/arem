mod actions;
mod completion;
mod diagnostics;
mod imports;
mod outline;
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
    CodeActionKind, CodeActionOptions, CodeActionParams, CodeActionProviderCapability,
    CompletionOptions, DocumentFormattingParams, DocumentHighlight, DocumentHighlightKind,
    DocumentHighlightParams, DocumentSymbolParams, FoldingRangeParams, GotoDefinitionParams, Hover,
    HoverContents, HoverParams, Location, MarkupContent, MarkupKind, PositionEncodingKind,
    ServerCapabilities, TextDocumentPositionParams, TextDocumentSyncCapability,
    TextDocumentSyncKind, TextDocumentSyncOptions, TextEdit, Uri,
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
    let client = connection.initialize(serde_json::to_value(ServerCapabilities {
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
        document_highlight_provider: Some(lsp_types::OneOf::Left(true)),
        document_formatting_provider: Some(lsp_types::OneOf::Left(true)),
        document_symbol_provider: Some(lsp_types::OneOf::Left(true)),
        folding_range_provider: Some(lsp_types::FoldingRangeProviderCapability::Simple(true)),
        code_action_provider: Some(CodeActionProviderCapability::Options(CodeActionOptions {
            code_action_kinds: Some(vec![
                CodeActionKind::QUICKFIX,
                CodeActionKind::SOURCE_ORGANIZE_IMPORTS,
            ]),
            ..CodeActionOptions::default()
        })),
        completion_provider: Some(CompletionOptions {
            trigger_characters: Some(vec![".".into(), "(".into(), ",".into()]),
            ..CompletionOptions::default()
        }),
        ..ServerCapabilities::default()
    })?)?;
    let mut server = Server {
        versioned_edits: client
            .pointer("/capabilities/workspace/workspaceEdit/documentChanges")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false),
        ..Server::default()
    };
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
    versioned_edits: bool,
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
            request::CodeActionRequest::METHOD => {
                serde_json::from_value::<CodeActionParams>(request.params)
                    .map(|params| json!(self.code_actions(params)))
            }
            request::DocumentHighlightRequest::METHOD => {
                serde_json::from_value::<DocumentHighlightParams>(request.params)
                    .map(|params| json!(self.highlights(params.text_document_position_params)))
            }
            request::Formatting::METHOD => {
                serde_json::from_value::<DocumentFormattingParams>(request.params)
                    .map(|params| json!(self.formatting(&params.text_document.uri)))
            }
            request::DocumentSymbolRequest::METHOD => {
                serde_json::from_value::<DocumentSymbolParams>(request.params).map(|params| {
                    json!(
                        self.documents
                            .get(params.text_document.uri.as_str())
                            .and_then(|document| outline::symbols(&document.text))
                    )
                })
            }
            request::FoldingRangeRequest::METHOD => {
                serde_json::from_value::<FoldingRangeParams>(request.params).map(|params| {
                    json!(
                        self.documents
                            .get(params.text_document.uri.as_str())
                            .and_then(|document| outline::folds(&document.text))
                    )
                })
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

    fn formatting(&self, uri: &Uri) -> Option<Vec<TextEdit>> {
        let source = &self.documents.get(uri.as_str())?.text;
        let formatted = aremfmt::format(source).ok()?;
        Some(
            text::formatting_edit(source, &formatted)
                .into_iter()
                .collect(),
        )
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
        if let Some(location) = self.import_definition(&params) {
            return Some(location);
        }
        let (checked, offset) = self.query(params)?;
        let entry = checked.entry();
        let (_, target) = at(entry.references.iter().chain(&entry.trait_methods), offset)?;
        let source = &checked.project.modules.get(&target.module)?.source;
        Some(Location::new(
            self.uri(&target.module)?,
            text::range(source, target.span),
        ))
    }

    fn import_definition(&self, params: &TextDocumentPositionParams) -> Option<Location> {
        let document = self.documents.get(params.text_document.uri.as_str())?;
        let cursor = text::offset_at(&document.text, params.position)?;
        let tokens = aremc::lexer::lex(&document.text).ok()?;
        let before = tokens.partition_point(|token| token.span.start <= cursor);
        let start = tokens[..before].iter().rposition(imports::is_directive)?;
        let directive = imports::directive(&tokens[start..])?;
        if cursor < directive.path_span.start || cursor >= directive.path_span.end {
            return None;
        }
        let project = aremgo::DocumentProject::for_completion(&document.path);
        let module = project
            .importable_modules(&self.overlays())
            .into_iter()
            .find(|module| module.name == directive.path)?;
        Some(Location::new(
            self.uri(module.path())?,
            lsp_types::Range::default(),
        ))
    }

    fn highlights(&self, params: TextDocumentPositionParams) -> Option<Vec<DocumentHighlight>> {
        let (checked, offset) = self.query(params)?;
        let references = &checked.entry().references;
        let target = at(references.iter(), offset)
            .map(|(_, target)| target)
            .or_else(|| {
                references
                    .values()
                    .filter(|target| {
                        target.module == checked.project.entry
                            && target.span.start <= offset
                            && offset < target.span.end
                    })
                    .min_by_key(|target| target.span.end - target.span.start)
            })?;
        let mut occurrences: BTreeMap<_, _> = references
            .iter()
            .filter(|(_, resolved)| *resolved == target)
            .map(|(span, _)| (*span, DocumentHighlightKind::READ))
            .collect();
        if target.module == checked.project.entry {
            occurrences.insert(target.span, DocumentHighlightKind::WRITE);
        }
        let source = &checked.project.modules[&checked.project.entry].source;
        let lines = text::LineIndex::new(source);
        Some(
            occurrences
                .into_iter()
                .map(|(span, kind)| DocumentHighlight {
                    range: lines.range(span),
                    kind: Some(kind),
                })
                .collect(),
        )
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
