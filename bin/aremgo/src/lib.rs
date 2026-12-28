//! Shared project loading for the Aremgo command and editor tooling.

pub mod cargo;
pub mod dependencies;
mod editor;
pub mod manifest;
pub mod stdlib_vendor;
pub mod workspace;

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

pub use editor::{DocumentProject, RustDiagnostic, RustWorkspace, check_document};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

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
