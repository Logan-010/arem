use std::collections::BTreeSet;

use crate::infer::{Completion, CompletionScope};
use crate::lexer::{Token, TokenKind, lex};
use crate::stdlib::{self, BUNDLED_TIERS};

use super::*;

pub struct ImportableModule {
    pub name: Vec<String>,
    path: PathBuf,
}

/// Enumerate modules visible to this importer, including unsaved files.
pub fn importable_modules(entry: &Path, sources: Sources<'_>) -> Vec<ImportableModule> {
    let root = sources.source_root.or_else(|| entry.parent());
    let mut modules = BTreeMap::new();
    for bundled in stdlib::modules() {
        let tier = bundled.name[0];
        if sources.bundle == Some(tier)
            || sources.bundle == Some("Core") && tier != "Core"
            || sources.bundle == Some("Alloc") && !matches!(tier, "Core" | "Alloc")
        {
            continue;
        }
        let name = bundled.name.iter().map(|part| (*part).to_owned()).collect();
        modules.insert(name, PathBuf::from(bundled.path));
    }

    if let Some(root) = root {
        if let Some(tier) = sources.bundle {
            for (mut name, path) in files(root, sources) {
                if name != [tier] {
                    name.insert(0, tier.into());
                }
                modules.insert(name, path);
            }
        } else {
            let aliases = sources.imports.and_then(|imports| imports.get(root));
            for location in root_or_tests(root, entry, sources).into_iter().flatten() {
                for (name, path) in files(location, sources) {
                    if !BUNDLED_TIERS.contains(&name[0].as_str())
                        && aliases.is_none_or(|aliases| !aliases.contains_key(&name[0]))
                    {
                        modules.insert(name, path);
                    }
                }
            }
            if let Some(aliases) = aliases {
                for (alias, dependency) in aliases {
                    for (mut name, path) in files(dependency, sources) {
                        name.insert(0, alias.clone());
                        modules.insert(name, path);
                    }
                }
            }
        }
    }
    modules
        .into_iter()
        .filter(|(_, path)| path != entry)
        .map(|(name, path)| ImportableModule { name, path })
        .collect()
}

fn root_or_tests<'a>(root: &'a Path, entry: &Path, sources: Sources<'a>) -> [Option<&'a Path>; 2] {
    [
        Some(root),
        sources.test_root.filter(|tests| entry.starts_with(tests)),
    ]
}

fn is_identifier(name: &str) -> bool {
    matches!(lex(name).as_deref(), Ok([Token { kind: TokenKind::Identifier(spelling), .. }]) if spelling == name)
}

fn files(root: &Path, sources: Sources<'_>) -> Vec<(Vec<String>, PathBuf)> {
    let skip_build = sources.source_root.is_none();
    let mut names: BTreeSet<_> = stdlib::source_files_in(root, |path| {
        path.file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| {
                is_identifier(name) && !(skip_build && matches!(name, "target" | "vendor"))
            })
    })
    .unwrap_or_default()
    .into_iter()
    .collect();
    if let Some(overlays) = sources.overlays {
        names.extend(overlays.keys().filter_map(|path| {
            path.strip_prefix(root)
                .ok()
                .filter(|path| path.extension().is_some_and(|ext| ext == "arem"))
                .map(Path::to_owned)
        }));
    }
    names
        .into_iter()
        .filter_map(|relative| {
            let path = sources.canonicalize(&root.join(&relative)).ok()?;
            if !path.starts_with(root) {
                return None;
            }
            let name = relative.with_extension("");
            let name: Vec<_> = name
                .iter()
                .map(|part| {
                    part.to_str()
                        .filter(|name| is_identifier(name))
                        .map(str::to_owned)
                })
                .collect::<Option<_>>()?;
            (!name.is_empty()).then_some((name, path))
        })
        .collect()
}

impl ImportableModule {
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Use the ordinary checker for types, final visibility, and re-exports.
    pub fn values(&self, entry: &Path, sources: Sources<'_>, prefix: &str) -> Vec<Completion> {
        self.complete_values(entry, sources, prefix)
            .items
            .into_iter()
            .filter(|item| {
                matches!(
                    item.kind,
                    crate::infer::CompletionKind::Value | crate::infer::CompletionKind::Function
                )
            })
            .collect()
    }

    pub fn complete_values(
        &self,
        entry: &Path,
        sources: Sources<'_>,
        prefix: &str,
    ) -> CompletionScope {
        let bundled = stdlib::by_path(&self.path);
        let text = bundled
            .map(|module| module.source.into())
            .or_else(|| sources.overlays?.get(&self.path).cloned())
            .or_else(|| fs::read_to_string(&self.path).ok());
        if !text.is_some_and(|text| may_export(&text, prefix)) {
            return CompletionScope::default();
        }
        let project = if bundled.is_some() {
            load_bundled(&self.name)
        } else {
            load_sources(&self.path, sources)
        };
        project
            .ok()
            .filter(|project| !project.modules.contains_key(entry))
            .and_then(|project| {
                let items = crate::infer::complete_exports(&project, prefix).ok()?;
                Some(CompletionScope {
                    items,
                    modules: project.modules,
                    ..CompletionScope::default()
                })
            })
            .unwrap_or_default()
    }
}

fn may_export(source: &str, prefix: &str) -> bool {
    if !source.contains(prefix) && !source.contains("public") {
        return false;
    }
    crate::parser::parse(source).is_ok_and(|module| {
        module.items.iter().any(|item| match item {
            Item::Let(bindings) => bindings
                .iter()
                .any(|binding| binding.public && binding.name.starts_with(prefix)),
            Item::Foreign(declaration) => {
                declaration.public && declaration.name.starts_with(prefix)
            }
            Item::Type(declaration) => {
                declaration.public
                    && (declaration.name.starts_with(prefix)
                        || !declaration.opaque
                            && declaration
                                .constructors
                                .iter()
                                .any(|constructor| constructor.name.starts_with(prefix)))
            }
            Item::Trait(declaration) => declaration.public && declaration.name.starts_with(prefix),
            Item::Open {
                public: true,
                rust: false,
                selectors,
                ..
            } => selectors.as_ref().is_none_or(|selectors| {
                selectors
                    .iter()
                    .any(|selector| match &selector.constructors {
                        None => selector.name.starts_with(prefix),
                        Some(constructors) => {
                            constructors.iter().any(|name| name.starts_with(prefix))
                        }
                    })
            }),
            _ => false,
        })
    })
}
