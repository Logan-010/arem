use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub const BUNDLED_TIERS: &[&str] = &["Core", "Alloc", "Std", "Test"];

/// Return the source files relative to the package's src directory.
pub fn source_files(root: &Path) -> io::Result<Vec<PathBuf>> {
    fn visit(root: &Path, dir: &Path, files: &mut Vec<PathBuf>) -> io::Result<()> {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let path = entry.path();
            let kind = entry.file_type()?;
            if kind.is_dir() {
                visit(root, &path, files)?;
            } else if kind.is_file() && path.extension().is_some_and(|ext| ext == "arem") {
                files.push(path.strip_prefix(root).unwrap().to_owned());
            }
        }
        Ok(())
    }

    let mut files = Vec::new();
    visit(root, root, &mut files)?;
    files.sort();
    Ok(files)
}
