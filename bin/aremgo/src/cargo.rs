use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::process::Command;

use serde::Serialize;

use crate::manifest::Manifest;
use crate::{Result, atomic_write};

#[derive(Serialize)]
struct CargoPackage<'a> {
    name: &'a str,
    version: &'a str,
    edition: &'static str,
    publish: bool,
    autobins: bool,
}

pub struct Targets<'a, T> {
    pub lib: Option<&'static str>,
    pub main: bool,
    pub tests: &'a [T],
    pub editor: bool,
    pub ignore_default_run: bool,
}

pub fn write_manifest(
    path: &Path,
    root: &Path,
    manifest: &Manifest,
    dependencies: &BTreeMap<String, toml::Value>,
    targets: Targets<'_, impl Serialize>,
) -> Result<()> {
    let mut cargo = manifest.cargo.clone();
    let mut package: toml::Table = toml::Value::try_from(CargoPackage {
        name: &manifest.package.name,
        version: &manifest.package.version,
        edition: "2024",
        publish: false,
        autobins: false,
    })?
    .try_into()?;
    if let Some(raw) = cargo.remove("package") {
        let raw: toml::Table = raw.try_into()?;
        for key in ["name", "version"] {
            if raw
                .get(key)
                .is_some_and(|value| package.get(key) != Some(value))
            {
                return Err(format!("set `{key}` in `[package]`, not `[cargo.package]`").into());
            }
        }
        package.extend(raw);
    }
    if targets.editor {
        for key in ["lib", "bin", "example", "test", "bench"] {
            cargo.remove(key);
        }
        for key in ["autobins", "autoexamples", "autotests", "autobenches"] {
            package.insert(key.into(), false.into());
        }
    }
    if targets.editor || targets.ignore_default_run {
        package.remove("default-run");
    }
    if package.get("build").and_then(toml::Value::as_bool) == Some(true) {
        package.insert("build".into(), "build.rs".into());
    }
    for key in ["build", "readme", "license-file", "workspace"] {
        rebase_path(&mut package, key, root)?;
    }
    let external_workspace = package.contains_key("workspace");
    cargo.insert("package".into(), package.into());

    rebase_cargo_paths(&mut cargo, root)?;
    cargo.insert("dependencies".into(), toml::Value::try_from(dependencies)?);
    if !external_workspace {
        cargo
            .entry("workspace")
            .or_insert_with(|| toml::Table::new().into());
    }
    if let Some(path) = targets.lib {
        let lib = cargo
            .entry("lib")
            .or_insert_with(|| toml::Table::new().into())
            .as_table_mut()
            .ok_or("`cargo.lib` must be a table")?;
        if lib.contains_key("path") {
            return Err("`cargo.lib.path` conflicts with the generated Arem library".into());
        }
        lib.insert("path".into(), path.into());
        lib.entry("doctest").or_insert(false.into());
    }
    if targets.main {
        let bins = target_array(&mut cargo, "bin")?;
        if bins.iter().any(|bin| {
            bin.get("name").and_then(toml::Value::as_str) == Some(&manifest.package.name)
        }) {
            return Err(format!(
                "`cargo.bin` target `{}` conflicts with the generated Arem executable",
                manifest.package.name
            )
            .into());
        }
        bins.push(
            toml::Table::from_iter([
                ("name".into(), manifest.package.name.clone().into()),
                ("path".into(), "src/main.rs".into()),
            ])
            .into(),
        );
    }
    if !targets.tests.is_empty() {
        for test in targets.tests {
            target_array(&mut cargo, "test")?.push(toml::Value::try_from(test)?);
        }
    }
    atomic_write(path, &toml::to_string_pretty(&cargo)?)
}

fn target_array<'a>(cargo: &'a mut toml::Table, key: &str) -> Result<&'a mut Vec<toml::Value>> {
    cargo
        .entry(key)
        .or_insert_with(|| toml::Value::Array(Vec::new()))
        .as_array_mut()
        .ok_or_else(|| format!("`cargo.{key}` must be an array of tables").into())
}

fn rebase_cargo_paths(cargo: &mut toml::Table, root: &Path) -> Result<()> {
    if let Some(lib) = cargo.get_mut("lib").and_then(toml::Value::as_table_mut) {
        rebase_path(lib, "path", root)?;
    }
    for key in ["bin", "example", "test", "bench"] {
        if let Some(targets) = cargo.get_mut(key) {
            for target in targets
                .as_array_mut()
                .ok_or_else(|| format!("`cargo.{key}` must be an array of tables"))?
            {
                rebase_path(
                    target
                        .as_table_mut()
                        .ok_or_else(|| format!("`cargo.{key}` entries must be tables"))?,
                    "path",
                    root,
                )?;
            }
        }
    }
    for key in ["dev-dependencies", "build-dependencies", "replace"] {
        rebase_dependencies(cargo.get_mut(key), root)?;
    }
    if let Some(patches) = cargo.get_mut("patch").and_then(toml::Value::as_table_mut) {
        for (_, dependencies) in patches {
            rebase_dependencies(Some(dependencies), root)?;
        }
    }
    if let Some(targets) = cargo.get_mut("target").and_then(toml::Value::as_table_mut) {
        for target in targets
            .iter_mut()
            .filter_map(|(_, value)| value.as_table_mut())
        {
            for key in ["dependencies", "dev-dependencies", "build-dependencies"] {
                rebase_dependencies(target.get_mut(key), root)?;
            }
        }
    }
    if let Some(workspace) = cargo
        .get_mut("workspace")
        .and_then(toml::Value::as_table_mut)
    {
        rebase_dependencies(workspace.get_mut("dependencies"), root)?;
        if let Some(package) = workspace
            .get_mut("package")
            .and_then(toml::Value::as_table_mut)
        {
            for key in ["readme", "license-file"] {
                rebase_path(package, key, root)?;
            }
        }
    }
    Ok(())
}

fn rebase_dependencies(value: Option<&mut toml::Value>, root: &Path) -> Result<()> {
    if let Some(dependencies) = value.and_then(toml::Value::as_table_mut) {
        for dependency in dependencies
            .iter_mut()
            .filter_map(|(_, value)| value.as_table_mut())
        {
            rebase_path(dependency, "path", root)?;
        }
    }
    Ok(())
}

fn rebase_path(table: &mut toml::Table, key: &str, root: &Path) -> Result<()> {
    if let Some(value) = table.get_mut(key)
        && let Some(path) = value.as_str()
        && Path::new(path).is_relative()
    {
        let absolute = root.join(path);
        *value = absolute
            .to_str()
            .ok_or_else(|| format!("Cargo path must be UTF-8: {}", absolute.display()))?
            .into();
    }
    Ok(())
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
