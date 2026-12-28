use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

use glob::{MatchOptions, Pattern, glob_with};
use serde::Deserialize;

use crate::manifest::{MANIFEST, Manifest};
use crate::{Result, canonical, read};

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub(crate) struct WorkspaceSpec {
    #[serde(default)]
    members: Vec<String>,
    #[serde(default)]
    exclude: Vec<String>,
    default_members: Option<Vec<String>>,
}

pub struct Workspace {
    pub root: PathBuf,
    members: BTreeMap<String, PathBuf>,
    defaults: BTreeSet<PathBuf>,
}

impl Workspace {
    pub fn find(project: &Path) -> Result<Option<Self>> {
        for root in project.ancestors() {
            let path = root.join(MANIFEST);
            if !path.try_exists()? {
                continue;
            }
            let table: toml::Table = toml::from_str(&read(&path)?)
                .map_err(|error| format!("{}: {error}", path.display()))?;
            let Some(spec) = table.get("workspace") else {
                continue;
            };
            let spec: WorkspaceSpec = spec
                .clone()
                .try_into()
                .map_err(|error| format!("{}: {error}", path.display()))?;
            let workspace = Self::load(root, spec, table.contains_key("package"))?;
            return Ok(
                (root == project || workspace.members.values().any(|path| path == project))
                    .then_some(workspace),
            );
        }
        Ok(None)
    }

    fn load(root: &Path, spec: WorkspaceSpec, root_package: bool) -> Result<Self> {
        let excluded = patterns(&spec.exclude)?;
        let mut paths = expand(root, &spec.members, &excluded)?;
        if root_package {
            paths.insert(root.to_owned());
        }
        if paths.is_empty() {
            return Err(format!("{}: workspace has no packages", root.display()).into());
        }
        let mut members = BTreeMap::new();
        for path in &paths {
            let manifest = Manifest::load(path)?;
            if path != root && manifest.workspace.is_some() {
                return Err(format!(
                    "{}: a workspace member cannot define a nested workspace",
                    path.display()
                )
                .into());
            }
            let name = manifest.package.name;
            if members.insert(name.clone(), path.clone()).is_some() {
                return Err(
                    format!("{}: duplicate workspace package `{name}`", root.display()).into(),
                );
            }
        }
        let defaults = match spec.default_members {
            Some(defaults) => {
                let defaults = expand(root, &defaults, &excluded)?;
                if defaults.is_empty() || !defaults.is_subset(&paths) {
                    return Err(format!(
                        "{}: default-members must select workspace members",
                        root.display()
                    )
                    .into());
                }
                defaults
            }
            None if root_package => BTreeSet::from([root.to_owned()]),
            None => paths,
        };
        Ok(Self {
            root: root.into(),
            members,
            defaults,
        })
    }

    pub fn select(&self, project: &Path, packages: &[String], all: bool) -> Result<Vec<PathBuf>> {
        if all {
            return Ok(self.members.values().cloned().collect());
        }
        if !packages.is_empty() {
            let mut selected = BTreeSet::new();
            for name in packages {
                let path = self.members.get(name).ok_or_else(|| {
                    format!(
                        "{}: no workspace package named `{name}`",
                        self.root.display()
                    )
                })?;
                selected.insert(path.clone());
            }
            return Ok(selected.into_iter().collect());
        }
        if project == self.root {
            return Ok(self.defaults.iter().cloned().collect());
        }
        Ok(vec![project.into()])
    }
}

fn patterns(entries: &[String]) -> Result<Vec<Pattern>> {
    entries
        .iter()
        .map(|entry| {
            if entry.is_empty()
                || Path::new(entry)
                    .components()
                    .any(|part| !matches!(part, Component::Normal(_) | Component::CurDir))
            {
                return Err(format!(
                    "workspace path `{entry}` must be relative and inside the workspace"
                )
                .into());
            }
            Ok(Pattern::new(entry)?)
        })
        .collect()
}

fn expand(root: &Path, entries: &[String], excluded: &[Pattern]) -> Result<BTreeSet<PathBuf>> {
    let options = MatchOptions {
        require_literal_separator: true,
        require_literal_leading_dot: true,
        ..MatchOptions::new()
    };
    let root_pattern = Pattern::escape(root.to_str().ok_or("workspace root must be UTF-8")?);
    let mut paths = BTreeSet::new();
    for (entry, pattern) in entries.iter().zip(patterns(entries)?) {
        let wildcard = entry.contains(['*', '?', '[']);
        let candidates = if wildcard {
            glob_with(&format!("{root_pattern}/{pattern}"), options)?
                .collect::<std::result::Result<Vec<_>, _>>()?
        } else {
            vec![root.join(entry)]
        };
        for path in candidates {
            let relative = path.strip_prefix(root)?;
            if excluded
                .iter()
                .any(|pattern| pattern.matches_path_with(relative, options))
            {
                continue;
            }
            if wildcard && (relative.starts_with("target") || !path.join(MANIFEST).is_file()) {
                continue;
            }
            let path = canonical(&path)?;
            if !path.starts_with(root) {
                return Err(format!(
                    "{}: workspace member resolves outside {}",
                    path.display(),
                    root.display()
                )
                .into());
            }
            paths.insert(path);
        }
    }
    Ok(paths)
}
