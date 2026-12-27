use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::process::Command;

use serde::Serialize;

use crate::manifest::Package;
use crate::{Result, atomic_write};

#[derive(Serialize)]
struct CargoManifest<'a, T> {
    package: CargoPackage<'a>,
    dependencies: &'a BTreeMap<String, toml::Value>,
    workspace: toml::Table,
    lib: Option<CargoLib>,
    #[serde(rename = "test", skip_serializing_if = "<[T]>::is_empty")]
    tests: &'a [T],
}

#[derive(Serialize)]
struct CargoPackage<'a> {
    name: &'a str,
    version: &'a str,
    edition: &'static str,
    publish: bool,
    autobins: bool,
}

#[derive(Serialize)]
struct CargoLib {
    path: &'static str,
    doctest: bool,
}

pub fn write_manifest(
    path: &Path,
    package: &Package,
    dependencies: &BTreeMap<String, toml::Value>,
    lib: Option<&'static str>,
    tests: &[impl Serialize],
) -> Result<()> {
    atomic_write(
        path,
        &toml::to_string_pretty(&CargoManifest {
            package: CargoPackage {
                name: &package.name,
                version: &package.version,
                edition: "2024",
                publish: false,
                autobins: lib.is_none(),
            },
            dependencies,
            workspace: toml::Table::new(),
            lib: lib.map(|path| CargoLib {
                path,
                doctest: false,
            }),
            tests,
        })?,
    )
}

pub fn seed_lock(path: &Path, lock: &str) -> Result<()> {
    if lock.is_empty() {
        match fs::remove_file(path) {
            Ok(()) => {}
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        Ok(())
    } else {
        atomic_write(path, lock)
    }
}

pub fn command(root: &Path, action: &str, manifest: &Path, target: &Path) -> Command {
    let mut cargo = manifest_command(root, action, manifest);
    cargo.arg("--target-dir").arg(target);
    cargo
}

pub fn vendor(root: &Path, manifest: &Path) -> Command {
    let mut cargo = manifest_command(root, "vendor", manifest);
    cargo.args(["--no-delete", "--versioned-dirs", "vendor"]);
    cargo
}

fn manifest_command(root: &Path, action: &str, manifest: &Path) -> Command {
    let mut cargo = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
    cargo
        .current_dir(root)
        .arg(action)
        .arg("--manifest-path")
        .arg(manifest);
    cargo
}
