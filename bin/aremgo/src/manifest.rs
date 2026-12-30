use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{Result, canonical, read};

pub const MANIFEST: &str = "Aremgo.toml";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub package: Package,
    #[serde(default)]
    pub(crate) workspace: Option<crate::workspace::WorkspaceSpec>,
    #[serde(default)]
    pub dependencies: BTreeMap<String, Dependency>,
    #[serde(default)]
    pub cargo: toml::Table,
}

#[derive(Deserialize)]
#[serde(untagged)]
pub enum Dependency {
    Git(GitSpec),
    Path(PathSpec),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PathSpec {
    pub path: PathBuf,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Package {
    pub name: String,
    #[serde(default = "default_version")]
    pub version: String,
    pub bundle: Option<String>,
}

fn default_version() -> String {
    "0.1.0".into()
}

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(deny_unknown_fields)]
pub struct GitSpec {
    pub git: String,
    pub branch: Option<String>,
    pub tag: Option<String>,
    pub rev: Option<String>,
}

impl GitSpec {
    pub fn reference(&self) -> String {
        if let Some(branch) = &self.branch {
            format!("refs/remotes/origin/{branch}")
        } else if let Some(tag) = &self.tag {
            format!("refs/tags/{tag}")
        } else {
            self.rev.clone().unwrap_or_else(|| "HEAD".into())
        }
    }

    fn validate(&self) -> Result<()> {
        let selectors = [&self.branch, &self.tag, &self.rev];
        if self.git.trim().is_empty() || selectors.iter().filter(|r| r.is_some()).count() > 1 {
            return Err("expected a Git URL and at most one of `branch`, `tag`, or `rev`".into());
        }
        if !Path::new(&self.git).is_absolute() && !self.git.contains(':') {
            return Err("use a Git URL or an absolute repository path".into());
        }
        if selectors.into_iter().flatten().any(|r| r.trim().is_empty()) {
            return Err("Git reference must not be empty".into());
        }
        Ok(())
    }
}

impl Manifest {
    pub(crate) fn cargo_dependencies(&self) -> Option<&toml::Table> {
        self.cargo
            .get("dependencies")
            .and_then(toml::Value::as_table)
    }

    pub fn has_cargo_dependency_sections(&self) -> bool {
        [
            "build-dependencies",
            "dev-dependencies",
            "target",
            "patch",
            "replace",
            "workspace",
        ]
        .into_iter()
        .any(|key| self.cargo.contains_key(key))
    }

    pub fn load(root: &Path) -> Result<Self> {
        let path = root.join(MANIFEST);
        if !canonical(&path)?.starts_with(root) {
            return Err(format!("{} resolves outside the package", path.display()).into());
        }
        Self::parse(&read(&path)?, &path)
    }

    pub(crate) fn parse(text: &str, path: &Path) -> Result<Self> {
        let manifest: Self = toml::from_str(text).map_err(|error| {
            if toml::from_str::<toml::Table>(text)
                .is_ok_and(|table| table.contains_key("rust-dependencies"))
            {
                format!(
                    "{}: `[rust-dependencies]` was replaced by `[cargo.dependencies]`",
                    path.display()
                )
            } else {
                format!("{}: {error}", path.display())
            }
        })?;
        if manifest.cargo.contains_key("dependencies") && manifest.cargo_dependencies().is_none() {
            return Err(format!("{}: `cargo.dependencies` must be a table", path.display()).into());
        }
        if !valid_package_name(&manifest.package.name) {
            return Err(format!(
                "{}: invalid package name `{}`",
                path.display(),
                manifest.package.name
            )
            .into());
        }
        if let Some(tier) = manifest.package.bundle.as_deref() {
            if !aremc::stdlib::BUNDLED_TIERS.contains(&tier) {
                return Err(format!("{}: unknown library tier `{tier}`", path.display()).into());
            }
            if !manifest.dependencies.is_empty()
                || (tier != "Std"
                    && !manifest
                        .cargo_dependencies()
                        .is_none_or(toml::Table::is_empty))
            {
                return Err(format!("{}: bundled libraries cannot declare Arem Git dependencies; only Std may declare external Rust crates", path.display()).into());
            }
            if manifest
                .cargo_dependencies()
                .into_iter()
                .flat_map(toml::Table::values)
                .any(|dependency| dependency.get("path").is_some())
            {
                return Err(format!(
                    "{}: bundled Rust dependencies must use a registry or Git source",
                    path.display()
                )
                .into());
            }
        }
        for (alias, spec) in &manifest.dependencies {
            let valid = !aremc::stdlib::BUNDLED_TIERS.contains(&alias.as_str())
                && alias
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'_')
                && aremc::parser::parse(&format!("open {alias}")).is_ok();
            if !valid {
                return Err(format!(
                    "{}: invalid Arem dependency alias `{alias}`",
                    path.display()
                )
                .into());
            }
            let result = match spec {
                Dependency::Git(spec) => spec.validate(),
                Dependency::Path(spec) if spec.path.as_os_str().is_empty() => {
                    Err("expected a nonempty path".into())
                }
                Dependency::Path(_) => Ok(()),
            };
            result.map_err(|error| format!("{}: dependency `{alias}`: {error}", path.display()))?;
        }
        Ok(manifest)
    }
}

pub fn valid_package_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}

pub fn discover(start: &Path) -> Result<PathBuf> {
    find_project(start)?
        .ok_or_else(|| format!("no {MANIFEST} found from {}", start.display()).into())
}

pub(crate) fn find_project(start: &Path) -> Result<Option<PathBuf>> {
    for dir in start.ancestors() {
        let path = dir.join(MANIFEST);
        match fs::metadata(&path) {
            Ok(metadata) if metadata.is_file() => return Ok(Some(dir.to_owned())),
            Ok(_) => return Err(format!("{} is not a file", path.display()).into()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("{}: {error}", path.display()).into()),
        }
    }
    Ok(None)
}
