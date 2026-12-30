//! Source-root-based loading of reachable `.arem` modules.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use crate::diagnostic::Diagnostic;
use crate::infer::CheckedModule;
use crate::lexer::Span;
use crate::syntax::{Item, Module};

#[derive(Debug)]
pub struct SourceModule {
    pub path: PathBuf,
    /// Canonical identity shared by an embedded module and its library source.
    pub bundled_id: Option<PathBuf>,
    pub source: String,
    pub syntax: Module,
    /// Logical imports mapped to canonical filesystem paths or bundled source IDs.
    pub dependencies: BTreeMap<Vec<String>, PathBuf>,
}

impl SourceModule {
    pub(crate) fn error(&self, diagnostic: Diagnostic) -> ProjectError {
        ProjectError {
            path: self.path.clone(),
            source: Some(self.source.clone()),
            diagnostic,
        }
    }
}

#[derive(Debug)]
pub struct Project {
    pub source_root: PathBuf,
    pub entry: PathBuf,
    pub modules: BTreeMap<PathBuf, SourceModule>,
    /// Dependencies before dependents, with each file or bundled module once.
    pub order: Vec<PathBuf>,
}

impl Project {
    pub fn uses_std(&self) -> bool {
        self.modules.values().any(|module| {
            module
                .bundled_id
                .as_ref()
                .is_some_and(|id| id.starts_with("Std"))
        })
    }
}

#[derive(Debug)]
pub struct CheckedProject {
    pub project: Project,
    pub modules: BTreeMap<PathBuf, CheckedModule>,
    pub(crate) check_main: bool,
}

impl CheckedProject {
    pub fn entry(&self) -> &CheckedModule {
        &self.modules[&self.project.entry]
    }

    pub(crate) fn declared_types(
        &self,
    ) -> impl Iterator<Item = (&SourceModule, &str, &crate::syntax::TypeDeclaration)> {
        self.project.order.iter().flat_map(move |path| {
            let source = &self.project.modules[path];
            source.syntax.items.iter().filter_map(move |item| {
                let Item::Type(declaration) = item else {
                    return None;
                };
                let name = self.modules[path].type_names[&declaration.span].as_str();
                Some((source, name, declaration))
            })
        })
    }
}

#[derive(Debug)]
pub struct ProjectError {
    pub path: PathBuf,
    pub source: Option<String>,
    pub diagnostic: Diagnostic,
}

impl fmt::Display for ProjectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(source) = &self.source {
            write!(f, "{}", self.diagnostic.render(&self.path, source))
        } else {
            write!(
                f,
                "{}: error: {}",
                self.path.display(),
                self.diagnostic.message
            )
        }
    }
}

impl std::error::Error for ProjectError {}

fn file_error(path: &Path, message: impl Into<String>) -> ProjectError {
    ProjectError {
        path: path.into(),
        source: None,
        diagnostic: Diagnostic {
            span: Span { start: 0, end: 0 },
            message: message.into(),
        },
    }
}

/// Load and check all reachable source modules without executing any code.
pub fn check_file(
    entry: &Path,
    source_root: Option<&Path>,
) -> Result<CheckedProject, ProjectError> {
    check_sources(
        entry,
        Sources {
            source_root,
            ..Sources::default()
        },
        true,
    )
}

/// Check an executable project with package-local import scopes. Each outer
/// key is a canonical package source root; inner keys map its direct dependency
/// aliases to canonical source roots.
pub fn check_package(
    entry: &Path,
    source_root: &Path,
    imports: &BTreeMap<PathBuf, BTreeMap<String, PathBuf>>,
) -> Result<CheckedProject, ProjectError> {
    check_sources(
        entry,
        Sources {
            source_root: Some(source_root),
            imports: Some(imports),
            ..Sources::default()
        },
        true,
    )
}

/// Check a separate test crate. Its modules may import helpers from the
/// canonical test root as well as the project's normal modules and dependencies.
pub fn check_integration_test(
    entry: &Path,
    source_root: &Path,
    test_root: &Path,
    imports: &BTreeMap<PathBuf, BTreeMap<String, PathBuf>>,
) -> Result<CheckedProject, ProjectError> {
    check_sources(
        entry,
        Sources {
            source_root: Some(source_root),
            test_root: Some(test_root),
            imports: Some(imports),
            ..Sources::default()
        },
        true,
    )
}

#[derive(Clone, Copy, Default)]
pub struct Sources<'a> {
    pub source_root: Option<&'a Path>,
    pub test_root: Option<&'a Path>,
    pub imports: Option<&'a BTreeMap<PathBuf, BTreeMap<String, PathBuf>>>,
    /// In-memory replacements, keyed by canonical absolute file paths.
    pub overlays: Option<&'a BTreeMap<PathBuf, String>>,
    /// Load this tier from the given source root instead of the embedded copy.
    pub bundle: Option<&'a str>,
}

/// Compile every module belonging to a standard-library project, even when the
/// namespace root does not re-export it.
pub fn check_library(root: &Path, tier: &str) -> Result<CheckedProject, ProjectError> {
    if !crate::stdlib::BUNDLED_TIERS.contains(&tier) {
        return Err(file_error(root, format!("unknown library tier `{tier}`")));
    }
    let root = fs::canonicalize(root)
        .map_err(|error| file_error(root, format!("cannot resolve source root: {error}")))?;
    let entry = root.join(format!("{tier}.arem"));
    if fs::canonicalize(&entry).as_deref().ok() != Some(entry.as_path()) {
        return Err(file_error(
            &entry,
            "expected a library entry file inside src",
        ));
    }
    check_library_files(
        &root,
        entry,
        Sources {
            bundle: Some(tier),
            ..Sources::default()
        },
        library_files(&root)?,
    )
}

/// Check all modules in a source library, which has no executable entry point.
pub fn check_source_library(
    root: &Path,
    sources: Sources<'_>,
) -> Result<Option<CheckedProject>, ProjectError> {
    let files = library_files(root)?;
    let Some(first) = files.first() else {
        return Ok(None);
    };
    check_library_files(root, root.join(first), sources, files).map(Some)
}

fn library_files(root: &Path) -> Result<Vec<PathBuf>, ProjectError> {
    crate::stdlib::source_files(root)
        .map_err(|error| file_error(root, format!("cannot list library sources: {error}")))
}

fn check_library_files(
    root: &Path,
    entry: PathBuf,
    sources: Sources<'_>,
    files: Vec<PathBuf>,
) -> Result<CheckedProject, ProjectError> {
    let mut loader = Loader {
        sources,
        root: root.to_owned(),
        modules: BTreeMap::new(),
        order: Vec::new(),
        stack: Vec::new(),
        in_memory: false,
    };
    loader.load_module(&entry)?;
    for file in files {
        loader.load_module(&root.join(file))?;
    }
    let project = Project {
        source_root: loader.root,
        entry,
        modules: loader.modules,
        order: loader.order,
    };
    let modules = crate::infer::check_project(&project, false)?;
    Ok(CheckedProject {
        project,
        modules,
        check_main: false,
    })
}

/// Check with the ordinary project loader and optional editor buffers.
/// Only an executable entry point should constrain `main` to `IO<Unit>`.
pub fn check_sources(
    entry: &Path,
    sources: Sources<'_>,
    check_main: bool,
) -> Result<CheckedProject, ProjectError> {
    let project = load_sources(entry, sources)?;
    let modules = crate::infer::check_project(&project, check_main)?;
    Ok(CheckedProject {
        project,
        modules,
        check_main,
    })
}

/// Query the compiler's scope at an editor probe inserted into an overlay.
pub fn complete_sources(
    entry: &Path,
    sources: Sources<'_>,
    probe: Span,
) -> Result<Vec<crate::infer::Completion>, ProjectError> {
    completion_scope(entry, sources, probe).map(|scope| scope.items)
}

/// Include the import context and insertion location for clients that add imports.
pub fn completion_scope(
    entry: &Path,
    sources: Sources<'_>,
    probe: Span,
) -> Result<crate::infer::CompletionScope, ProjectError> {
    let project = load_sources_through(entry, sources, Some(probe.end))?;
    let mut scope = crate::infer::complete_project(&project, probe);
    scope.modules = project.modules;
    Ok(scope)
}

mod completion;
pub use completion::{ImportableModule, importable_modules};

/// Check a bundled Core module and its dependencies under their canonical names,
/// without reading project sources or requiring a standard-library installation.
pub fn check_core(name: &[String]) -> Result<CheckedProject, ProjectError> {
    if name.first().is_none_or(|name| name != "Core") || crate::stdlib::find(name).is_none() {
        return Err(file_error(
            Path::new(&name.join(".")),
            format!("unknown Core module `{}`", name.join(".")),
        ));
    }
    check_bundled(name)
}

/// Check a bundled library module under its canonical identity.
pub fn check_bundled(name: &[String]) -> Result<CheckedProject, ProjectError> {
    let project = load_bundled(name)?;
    let modules = crate::infer::check_project(&project, true)?;
    Ok(CheckedProject {
        project,
        modules,
        check_main: true,
    })
}

fn load_bundled(name: &[String]) -> Result<Project, ProjectError> {
    let core = crate::stdlib::find(name).ok_or_else(|| {
        file_error(
            Path::new(&name.join(".")),
            format!("unknown bundled module `{}`", name.join(".")),
        )
    })?;
    let entry = PathBuf::from(core.path);
    let mut loader = Loader {
        sources: Sources::default(),
        root: PathBuf::new(),
        modules: BTreeMap::new(),
        order: Vec::new(),
        stack: Vec::new(),
        in_memory: true,
    };
    loader.load_module(&entry)?;
    Ok(Project {
        source_root: loader.root,
        entry,
        modules: loader.modules,
        order: loader.order,
    })
}

/// Imports are resolved from one fixed source root, never the process working
/// directory or the directory of each importer. Child imports need no parent file.
/// Bundled library imports resolve to bundled sources instead of this root.
pub fn load(entry: &Path, source_root: Option<&Path>) -> Result<Project, ProjectError> {
    load_sources(
        entry,
        Sources {
            source_root,
            ..Sources::default()
        },
    )
}

fn load_sources(entry: &Path, sources: Sources<'_>) -> Result<Project, ProjectError> {
    load_sources_through(entry, sources, None)
}

fn load_sources_through(
    entry: &Path,
    sources: Sources<'_>,
    through: Option<usize>,
) -> Result<Project, ProjectError> {
    if entry
        .extension()
        .is_none_or(|extension| extension != "arem")
    {
        return Err(file_error(
            entry,
            "source file must have an .arem extension",
        ));
    }
    let entry_path = sources
        .canonicalize(entry)
        .map_err(|error| file_error(entry, format!("cannot read source: {error}")))?;
    let root = sources.source_root.unwrap_or_else(|| {
        entry_path
            .parent()
            .expect("a source file has a parent directory")
    });
    let root = fs::canonicalize(root)
        .map_err(|error| file_error(root, format!("cannot resolve source root: {error}")))?;
    if !root.is_dir() {
        return Err(file_error(&root, "source root must be a directory"));
    }
    let mut loader = Loader {
        sources,
        root,
        modules: BTreeMap::new(),
        order: Vec::new(),
        stack: Vec::new(),
        in_memory: false,
    };
    loader.load_module_through(&entry_path, through)?;
    Ok(Project {
        source_root: loader.root,
        entry: entry_path,
        modules: loader.modules,
        order: loader.order,
    })
}

impl Sources<'_> {
    fn canonicalize(&self, path: &Path) -> std::io::Result<PathBuf> {
        match fs::canonicalize(path) {
            Err(error)
                if error.kind() == std::io::ErrorKind::NotFound
                    && self
                        .overlays
                        .is_some_and(|overlays| overlays.contains_key(path)) =>
            {
                Ok(path.to_owned())
            }
            result => result,
        }
    }
}

struct Loader<'a> {
    sources: Sources<'a>,
    root: PathBuf,
    modules: BTreeMap<PathBuf, SourceModule>,
    order: Vec<PathBuf>,
    stack: Vec<PathBuf>,
    in_memory: bool,
}

/// Check an AST with the same bundled Prelude and module rules as file inputs,
/// but never resolve project imports against the process working directory.
pub(crate) fn check_module(syntax: Module) -> Result<CheckedModule, Diagnostic> {
    let entry = PathBuf::from("Standalone.arem");
    let mut loader = Loader {
        sources: Sources::default(),
        root: PathBuf::new(),
        modules: BTreeMap::new(),
        order: Vec::new(),
        stack: Vec::new(),
        in_memory: true,
    };
    loader
        .load_parsed(&entry, String::new(), syntax)
        .map_err(|error| error.diagnostic)?;
    let project = Project {
        source_root: loader.root,
        entry: entry.clone(),
        modules: loader.modules,
        order: loader.order,
    };
    let mut checked =
        crate::infer::check_project(&project, true).map_err(|error| error.diagnostic)?;
    Ok(checked.remove(&entry).expect("checked standalone module"))
}

impl Loader<'_> {
    fn resolve_bundled(&self, logical: &[String]) -> Option<PathBuf> {
        if self.sources.bundle == Some(logical[0].as_str()) {
            let mut target = self.root.clone();
            target.extend(if logical.len() == 1 {
                logical
            } else {
                &logical[1..]
            });
            let target = target.with_extension("arem");
            // Embedded sources never consult disk; local library sources stay
            // inside src just like ordinary package imports.
            let canonical = self.sources.canonicalize(&target).ok()?;
            return (canonical == target).then_some(canonical);
        }
        crate::stdlib::find(logical).map(|module| PathBuf::from(module.path))
    }

    fn load_module(&mut self, path: &Path) -> Result<(), ProjectError> {
        self.load_module_through(path, None)
    }

    fn load_module_through(
        &mut self,
        path: &Path,
        through: Option<usize>,
    ) -> Result<(), ProjectError> {
        if self.modules.contains_key(path) {
            return Ok(());
        }
        let bundled = crate::stdlib::by_path(path);
        let source = if let Some(module) = bundled {
            module.source.to_owned()
        } else if let Some(source) = self
            .sources
            .overlays
            .and_then(|overlays| overlays.get(path))
        {
            source.clone()
        } else {
            fs::read_to_string(path)
                .map_err(|error| file_error(path, format!("cannot read source: {error}")))?
        };
        let syntax =
            crate::parser::parse_through(&source, through).map_err(|error| ProjectError {
                path: path.into(),
                source: Some(source.clone()),
                diagnostic: error.into(),
            })?;
        self.load_parsed(path, source, syntax)
    }

    fn load_parsed(
        &mut self,
        path: &Path,
        source: String,
        mut syntax: Module,
    ) -> Result<(), ProjectError> {
        let bundled_id = crate::stdlib::by_path(path)
            .map(|module| PathBuf::from(module.path))
            .or_else(|| {
                let tier = self.sources.bundle?;
                Some(Path::new(tier).join(path.strip_prefix(&self.root).ok()?))
            });
        if !matches!(syntax.items.first(), Some(Item::Unopen { path, selectors: None, .. }) if path == &["Core", "Prelude"])
        {
            syntax.items.insert(
                0,
                Item::Open {
                    public: false,
                    rust: false,
                    path: vec!["Core".into(), "Prelude".into()],
                    selectors: None,
                    span: Span { start: 0, end: 0 },
                },
            );
        }
        let tier = bundled_id
            .as_deref()
            .and_then(|id| id.iter().next()?.to_str())
            .map(str::to_owned);
        let mut module = SourceModule {
            path: path.into(),
            bundled_id,
            source,
            syntax,
            dependencies: BTreeMap::new(),
        };
        let tier = tier.as_deref();
        if matches!(tier, Some("Core" | "Alloc")) {
            let portable = |path: &str| {
                path.starts_with("core::") || (tier == Some("Alloc") && path.starts_with("alloc::"))
            };
            for item in &module.syntax.items {
                if let Item::Type(declaration) = item {
                    for attribute in declaration.all_rust_attributes() {
                        if attribute.paths().iter().any(|path| !portable(path)) {
                            return Err(module.error(Diagnostic {
                                span: attribute.span,
                                message: format!(
                                    "portable {} Rust attributes must use portable Rust paths",
                                    tier.unwrap()
                                ),
                            }));
                        }
                    }
                }
                let rust = match item {
                    Item::Type(declaration) => declaration.rust.as_deref(),
                    Item::Trait(declaration) => declaration.rust.as_deref(),
                    Item::Foreign(declaration) => Some(declaration.rust.as_str()),
                    Item::ForeignMacro(declaration) => Some(declaration.rust.as_str()),
                    _ => None,
                };
                let bundled_adapter = {
                    let id = module.bundled_id.as_deref();
                    (id == Some(Path::new("Core/Char.arem"))
                        && matches!(
                            rust,
                            Some(
                                "__arem::checked_scalar"
                                    | "__arem::ascii_str"
                                    | "__arem::is_ascii"
                                    | "__arem::len_utf8"
                                    | "__arem::utf8_bytes"
                                    | "__arem::to_ascii_lowercase"
                                    | "__arem::to_ascii_uppercase"
                            )
                        ))
                        || (id == Some(Path::new("Alloc/String.arem"))
                            && matches!(
                                rust,
                                Some("__arem::concat" | "__arem::chars" | "__arem::push_char")
                            ))
                        || (id == Some(Path::new("Alloc/Vec.arem"))
                            && matches!(rust, Some("__arem::push" | "__arem::len" | "__arem::pop")))
                };
                if rust.is_some_and(|path| !portable(path)) && !bundled_adapter {
                    return Err(module.error(Diagnostic { span: item.span(), message: format!("portable {} declarations cannot use hosted Rust paths or unavailable crates", tier.unwrap()) }));
                }
            }
        }
        self.stack.push(path.into());
        for logical in crate::operators::required_modules(&module.syntax) {
            let canonical = self.resolve_bundled(&logical).ok_or_else(|| {
                module.error(Diagnostic {
                    span: Span { start: 0, end: 0 },
                    message: format!("cannot load operator contract `{}`", logical.join(".")),
                })
            })?;
            if (logical == ["Std", "Async"] || logical == ["Core", "IO"]) && canonical == path {
                continue;
            }
            if self.stack.contains(&canonical) {
                return Err(module.error(Diagnostic {
                    span: Span { start: 0, end: 0 },
                    message: format!("cyclic operator contract import: {}", logical.join(".")),
                }));
            }
            self.load_module(&canonical)?;
            module.dependencies.insert(logical, canonical);
        }
        for item in &module.syntax.items {
            let Item::Open {
                rust: false,
                path: logical_path,
                span,
                ..
            } = item
            else {
                continue;
            };
            let canonical = if logical_path
                .first()
                .is_some_and(|name| crate::stdlib::BUNDLED_TIERS.contains(&name.as_str()))
            {
                if (tier == Some("Core") && logical_path[0] != "Core")
                    || (tier == Some("Alloc")
                        && !matches!(logical_path[0].as_str(), "Core" | "Alloc"))
                {
                    return Err(module.error(Diagnostic {
                        span: *span,
                        message: format!(
                            "portable {} modules cannot import {}",
                            tier.unwrap(),
                            logical_path[0]
                        ),
                    }));
                }
                self.resolve_bundled(logical_path).ok_or_else(|| {
                    module.error(Diagnostic {
                        span: *span,
                        message: format!(
                            "unknown {} module `{}`",
                            logical_path[0],
                            logical_path.join(".")
                        ),
                    })
                })?
            } else {
                if self.in_memory {
                    return Err(module.error(Diagnostic { span: *span, message: "module loading requires the file-based checker (project::check_file or aremc --check)".into() }));
                }
                if tier.is_some() {
                    return Err(module.error(Diagnostic {
                        span: *span,
                        message: "bundled library modules cannot import project modules".into(),
                    }));
                }
                let (root, components, test_root) = self.import_location(path, logical_path);
                if components.is_empty() {
                    return Err(module.error(Diagnostic {
                        span: *span,
                        message: format!(
                            "dependency alias `{}` must be followed by a module name",
                            logical_path[0]
                        ),
                    }));
                }
                let candidate = |root: &Path| {
                    let mut target = root.to_owned();
                    target.extend(components);
                    target.with_extension("arem")
                };
                let mut target = candidate(root);
                let (root, resolved) = if let Some(test_root) = test_root {
                    let test_target = candidate(test_root);
                    match self.sources.canonicalize(&test_target) {
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                            (root, self.sources.canonicalize(&target))
                        }
                        resolved => {
                            target = test_target;
                            (test_root, resolved)
                        }
                    }
                } else {
                    (root, self.sources.canonicalize(&target))
                };
                let canonical = resolved.map_err(|error| {
                    module.error(Diagnostic {
                        span: *span,
                        message: format!(
                            "cannot load module `{}` from {}: {error}",
                            logical_path.join("."),
                            target.display()
                        ),
                    })
                })?;
                if !canonical.starts_with(root) {
                    return Err(module.error(Diagnostic {
                        span: *span,
                        message: format!(
                            "module `{}` resolves outside the source root: {}",
                            logical_path.join("."),
                            canonical.display()
                        ),
                    }));
                }
                canonical
            };
            if self.stack.contains(&canonical) {
                let mut cycle: Vec<_> = self
                    .stack
                    .iter()
                    .map(|path| self.relative_name(path))
                    .collect();
                cycle.push(self.relative_name(&canonical));
                return Err(module.error(Diagnostic {
                    span: *span,
                    message: format!("cyclic module import: {}", cycle.join(" -> ")),
                }));
            }
            self.load_module(&canonical)?;
            module.dependencies.insert(logical_path.clone(), canonical);
        }
        self.stack.pop();
        self.order.push(path.into());
        self.modules.insert(path.into(), module);
        Ok(())
    }

    fn import_location<'a, 'b>(
        &'a self,
        importer: &Path,
        logical: &'b [String],
    ) -> (&'a Path, &'b [String], Option<&'a Path>) {
        let test_root = self
            .sources
            .test_root
            .filter(|root| importer.starts_with(root));
        let scope = self.sources.imports.and_then(|imports| {
            if test_root.is_some() {
                imports.get_key_value(&self.root)
            } else {
                importer
                    .ancestors()
                    .find_map(|path| imports.get_key_value(path))
            }
        });
        if let Some((root, dependencies)) = scope {
            if let Some(dependency) = dependencies.get(&logical[0]) {
                return (dependency, &logical[1..], None);
            }
            return (root, logical, test_root);
        }
        (&self.root, logical, test_root)
    }

    fn relative_name(&self, path: &Path) -> String {
        path.strip_prefix(&self.root)
            .unwrap_or(path)
            .display()
            .to_string()
    }
}

#[cfg(test)]
mod portability_tests {
    use super::*;

    #[test]
    fn core_rejects_hosted_imports_and_rust_paths() {
        for source in [
            "unopen Core.Prelude\nopen Std.IO",
            "unopen Core.Prelude\nopen Alloc.List",
            "unopen Core.Prelude\nopen Test",
            "unopen Core.Prelude\nforeign type Text = rust \"alloc::string::String\"",
            "unopen Core.Prelude\nforeign type Error = rust \"std::io::Error\"",
            "unopen Core.Prelude\nforeign write : String -> Unit = rust \"__arem::write_line\"",
        ] {
            let mut loader = Loader {
                sources: Sources::default(),
                root: PathBuf::new(),
                modules: BTreeMap::new(),
                order: Vec::new(),
                stack: Vec::new(),
                in_memory: true,
            };
            let syntax = crate::parser::parse(source).unwrap();
            let error = loader
                .load_parsed(Path::new("Core/IO.arem"), source.into(), syntax)
                .unwrap_err();
            assert!(
                error.diagnostic.message.contains("portable Core"),
                "{error}"
            );
        }
    }

    #[test]
    fn alloc_cannot_import_std_or_use_hosted_paths() {
        for source in [
            "unopen Core.Prelude\nopen Std.IO",
            "unopen Core.Prelude\nopen Test",
            "unopen Core.Prelude\nforeign type Error = rust \"std::io::Error\"",
        ] {
            let mut loader = Loader {
                sources: Sources::default(),
                root: PathBuf::new(),
                modules: BTreeMap::new(),
                order: Vec::new(),
                stack: Vec::new(),
                in_memory: true,
            };
            let error = loader
                .load_parsed(
                    Path::new("Alloc/Alloc.arem"),
                    source.into(),
                    crate::parser::parse(source).unwrap(),
                )
                .unwrap_err();
            assert!(
                error.diagnostic.message.contains("portable Alloc"),
                "{error}"
            );
        }
    }
}
