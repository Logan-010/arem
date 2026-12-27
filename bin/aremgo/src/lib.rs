//! Shared project loading for the Aremgo command and editor tooling.

pub mod dependencies;
pub mod manifest;

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use aremc::diagnostic::Diagnostic;
use aremc::lexer::Span;
use aremc::project::{CheckedProject, ProjectError, Sources, check_sources};

use dependencies::{Resolution, source_root};
use manifest::{MANIFEST, Manifest};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// Check editor buffers with Aremgo module and import rules. Editors only use
/// existing dependency pins and checkouts, and never download or build code.
pub fn check_document(
    entry: &Path,
    overlays: &BTreeMap<PathBuf, String>,
) -> std::result::Result<CheckedProject, ProjectError> {
    let mut sources = Sources {
        overlays: Some(overlays),
        ..Sources::default()
    };
    let parent = entry.parent().unwrap_or(entry);
    let Some(root) = manifest::find_project(parent).map_err(|error| project_error(entry, error))?
    else {
        return check_sources(entry, sources, true);
    };
    let manifest_path = root.join(MANIFEST);
    let config_error = |error| project_error(&manifest_path, error);
    let source = source_root(&root).map_err(config_error)?;
    let test_root = root.join("tests");
    let integration = entry.starts_with(&test_root);
    if !entry.starts_with(&source) && !integration {
        return check_sources(entry, sources, true);
    }
    let manifest = Manifest::load(&root).map_err(config_error)?;
    let mut resolution = Resolution::load(&root).map_err(config_error)?;
    resolution.cached_only = true;
    resolution
        .resolve(
            &root,
            source.clone(),
            &manifest,
            &root.join("target/aremgo/git"),
        )
        .map_err(config_error)?;
    sources.source_root = Some(&source);
    sources.test_root = integration.then_some(&test_root);
    sources.imports = Some(&resolution.imports);
    check_sources(
        entry,
        sources,
        integration || entry == source.join("Main.arem"),
    )
}

fn project_error(path: &Path, error: Box<dyn std::error::Error>) -> ProjectError {
    ProjectError {
        path: path.into(),
        source: fs::read_to_string(path).ok(),
        diagnostic: Diagnostic {
            span: Span { start: 0, end: 0 },
            message: error.to_string(),
        },
    }
}

pub fn canonical(path: &Path) -> Result<PathBuf> {
    fs::canonicalize(path).map_err(|error| format!("{}: {error}", path.display()).into())
}

pub fn read(path: &Path) -> Result<String> {
    fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()).into())
}

pub fn atomic_write(path: &Path, contents: &str) -> Result<()> {
    // Preserve timestamps for Cargo's incremental builds.
    if fs::read_to_string(path).ok().as_deref() == Some(contents) {
        return Ok(());
    }
    let mut file = tempfile::NamedTempFile::new_in(path.parent().expect("output has a parent"))?;
    file.write_all(contents.as_bytes())?;
    file.persist(path)
        .map_err(|error| format!("{}: {error}", path.display()))?;
    Ok(())
}
