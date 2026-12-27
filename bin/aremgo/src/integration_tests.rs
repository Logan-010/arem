use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use aremc::project::Sources;
use serde::Serialize;

use aremgo::manifest::valid_package_name;
use aremgo::{Result, canonical};

#[derive(Serialize)]
pub struct CargoTest {
    pub name: String,
    pub path: String,
}

pub fn compile(root: &Path, sources: Sources<'_>) -> Result<(Vec<(CargoTest, String)>, bool)> {
    let path = root.join("tests");
    let entries = match fs::read_dir(&path) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok((Vec::new(), false)),
        Err(error) => return Err(format!("{}: {error}", path.display()).into()),
    };
    let tests_root = canonical(&path)?;
    if tests_root != path {
        return Err(format!(
            "{}: the test directory must not be a symbolic link",
            path.display()
        )
        .into());
    }
    let mut files = entries.collect::<std::io::Result<Vec<_>>>()?;
    files.sort_by_key(|entry| entry.file_name());
    let mut tests = Vec::new();
    let mut uses_std = false;
    for file in files {
        let path = file.path();
        if path.extension().is_none_or(|extension| extension != "arem")
            || file.file_type()?.is_dir()
        {
            continue;
        }
        let name = path
            .file_stem()
            .and_then(|name| name.to_str())
            .filter(|name| valid_package_name(name))
            .ok_or_else(|| {
                format!(
                    "{}: expected a Cargo-compatible test target name",
                    path.display()
                )
            })?;
        let entry = canonical(&path)?;
        if !entry.starts_with(&tests_root) || !entry.is_file() {
            return Err(format!(
                "{}: expected a test file inside {}",
                path.display(),
                tests_root.display()
            )
            .into());
        }
        let checked = aremc::project::check_sources(
            &entry,
            Sources {
                test_root: Some(&tests_root),
                ..sources
            },
            true,
        )?;
        uses_std |= checked.project.uses_std();
        let rust = aremc::executable::emit_rust_integration_test(&checked)?;
        tests.push((
            CargoTest {
                name: name.into(),
                path: format!("integration-tests/{name}.rs"),
            },
            rust,
        ));
    }
    Ok((tests, uses_std))
}
