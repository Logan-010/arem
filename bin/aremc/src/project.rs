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
    pub source: String,
    pub syntax: Module,
    /// Logical import paths mapped to canonical source-file paths.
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
    /// Dependencies before their dependents, with each canonical file once.
    pub order: Vec<PathBuf>,
}

#[derive(Debug)]
pub struct CheckedProject {
    pub project: Project,
    pub modules: BTreeMap<PathBuf, CheckedModule>,
}

impl CheckedProject {
    pub fn entry(&self) -> &CheckedModule {
        &self.modules[&self.project.entry]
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
    let project = load(entry, source_root)?;
    let modules = crate::infer::check_project(&project)?;
    Ok(CheckedProject { project, modules })
}

/// Imports are resolved from one fixed source root, never the process working
/// directory or the directory of each importer. Child imports need no parent file.
pub fn load(entry: &Path, source_root: Option<&Path>) -> Result<Project, ProjectError> {
    if entry
        .extension()
        .is_none_or(|extension| extension != "arem")
    {
        return Err(file_error(
            entry,
            "source file must have an .arem extension",
        ));
    }
    let entry_path = fs::canonicalize(entry)
        .map_err(|error| file_error(entry, format!("cannot read source: {error}")))?;
    let root = source_root.unwrap_or_else(|| {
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
        root,
        modules: BTreeMap::new(),
        order: Vec::new(),
        stack: Vec::new(),
    };
    loader.load_module(&entry_path)?;
    Ok(Project {
        source_root: loader.root,
        entry: entry_path,
        modules: loader.modules,
        order: loader.order,
    })
}

struct Loader {
    root: PathBuf,
    modules: BTreeMap<PathBuf, SourceModule>,
    order: Vec<PathBuf>,
    stack: Vec<PathBuf>,
}

impl Loader {
    fn load_module(&mut self, path: &Path) -> Result<(), ProjectError> {
        if self.modules.contains_key(path) {
            return Ok(());
        }
        let source = fs::read_to_string(path)
            .map_err(|error| file_error(path, format!("cannot read source: {error}")))?;
        let syntax = crate::parser::parse(&source).map_err(|error| ProjectError {
            path: path.into(),
            source: Some(source.clone()),
            diagnostic: error.into(),
        })?;
        let mut module = SourceModule {
            path: path.into(),
            source,
            syntax,
            dependencies: BTreeMap::new(),
        };
        self.stack.push(path.into());
        for item in &module.syntax.items {
            let Item::Open {
                rust: false,
                path: logical_path,
                span,
            } = item
            else {
                continue;
            };
            let mut target = self.root.clone();
            for component in logical_path {
                target.push(component);
            }
            target.set_extension("arem");
            let canonical = fs::canonicalize(&target).map_err(|error| {
                module.error(Diagnostic {
                    span: *span,
                    message: format!(
                        "cannot load module `{}` from {}: {error}",
                        logical_path.join("."),
                        target.display()
                    ),
                })
            })?;
            if !canonical.starts_with(&self.root) {
                return Err(module.error(Diagnostic {
                    span: *span,
                    message: format!(
                        "module `{}` resolves outside the source root: {}",
                        logical_path.join("."),
                        canonical.display()
                    ),
                }));
            }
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

    fn relative_name(&self, path: &Path) -> String {
        path.strip_prefix(&self.root)
            .unwrap_or(path)
            .display()
            .to_string()
    }
}
