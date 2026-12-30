use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use aremc::diagnostic::Diagnostic;
use aremc::executable::RustCheck;
use aremc::lexer::Span;
use aremc::project::{CheckedProject, ImportableModule, ProjectError, Sources, check_sources};
pub use aremc::rust_diagnostics::RustDiagnostic;

use crate::dependencies::{Resolution, RustUsage, source_root};
use crate::manifest::{MANIFEST, Manifest, Package};
use crate::workspace::Workspace;
use crate::{Result, atomic_write, cargo, stdlib_vendor};

pub struct DocumentProject {
    entry: PathBuf,
    package: Option<EditorPackage>,
}

struct EditorPackage {
    root: PathBuf,
    source: PathBuf,
    test_root: Option<PathBuf>,
    manifest: Manifest,
    resolution: Resolution,
}

impl DocumentProject {
    /// Use Aremgo's normal manifest and pins without fetching or changing them.
    pub fn load(entry: &Path) -> std::result::Result<Self, ProjectError> {
        let package = Self::package(entry, true)?;
        Ok(Self {
            entry: entry.to_owned(),
            package,
        })
    }

    pub fn for_completion(entry: &Path) -> Self {
        Self {
            entry: entry.into(),
            package: Self::package(entry, false).ok().flatten(),
        }
    }

    fn package(
        entry: &Path,
        require_dependencies: bool,
    ) -> std::result::Result<Option<EditorPackage>, ProjectError> {
        let parent = entry.parent().unwrap_or(entry);
        let Some(root) =
            crate::manifest::find_project(parent).map_err(|error| project_error(entry, error))?
        else {
            return Ok(None);
        };
        let manifest_path = root.join(MANIFEST);
        let config_error = |error| project_error(&manifest_path, error);
        let source = source_root(&root).map_err(config_error)?;
        let test_root = root.join("tests");
        let integration = entry.starts_with(&test_root);
        if !entry.starts_with(&source) && !integration {
            return Ok(None);
        }
        let manifest = Manifest::load(&root).map_err(config_error)?;
        let workspace = Workspace::find(&root).map_err(config_error)?;
        let lock_root = workspace
            .as_ref()
            .map_or(root.as_path(), |workspace| workspace.root.as_path());
        let mut resolution = Resolution::load_member(
            lock_root,
            workspace.as_ref().map(|_| manifest.package.name.as_str()),
        )
        .map_err(config_error)?;
        resolution.cached_only = true;
        let resolved = resolution.resolve(
            &root,
            source.clone(),
            &manifest,
            &lock_root.join("target/aremgo/git"),
        );
        if require_dependencies {
            resolved.map_err(config_error)?;
        }
        Ok(Some(EditorPackage {
            root,
            source,
            test_root: integration.then_some(test_root),
            manifest,
            resolution,
        }))
    }

    fn sources<'a>(&'a self, overlays: &'a BTreeMap<PathBuf, String>) -> Sources<'a> {
        let package = self.package.as_ref();
        Sources {
            overlays: Some(overlays),
            source_root: package.map(|package| package.source.as_path()),
            test_root: package.and_then(|package| package.test_root.as_deref()),
            imports: package.map(|package| &package.resolution.imports),
            bundle: package.and_then(|package| package.manifest.package.bundle.as_deref()),
        }
    }

    pub fn check(
        &self,
        overlays: &BTreeMap<PathBuf, String>,
    ) -> std::result::Result<CheckedProject, ProjectError> {
        let check_main = self.package.as_ref().is_none_or(|package| {
            package.test_root.is_some()
                || (package.manifest.package.bundle.is_none()
                    && self.entry == package.source.join("Main.arem"))
        });
        check_sources(&self.entry, self.sources(overlays), check_main)
    }

    pub fn complete(
        &self,
        overlays: &BTreeMap<PathBuf, String>,
        probe: Span,
    ) -> std::result::Result<Vec<aremc::infer::Completion>, ProjectError> {
        aremc::project::complete_sources(&self.entry, self.sources(overlays), probe)
    }

    pub fn completion_scope(
        &self,
        overlays: &BTreeMap<PathBuf, String>,
        probe: Span,
    ) -> std::result::Result<aremc::infer::CompletionScope, ProjectError> {
        aremc::project::completion_scope(&self.entry, self.sources(overlays), probe)
    }

    pub fn importable_modules(
        &self,
        overlays: &BTreeMap<PathBuf, String>,
    ) -> Vec<ImportableModule> {
        aremc::project::importable_modules(&self.entry, self.sources(overlays))
    }

    pub fn module_values(
        &self,
        overlays: &BTreeMap<PathBuf, String>,
        module: &ImportableModule,
        prefix: &str,
    ) -> Vec<aremc::infer::Completion> {
        module.values(&self.entry, self.sources(overlays), prefix)
    }

    pub fn module_completion(
        &self,
        overlays: &BTreeMap<PathBuf, String>,
        module: &ImportableModule,
        prefix: &str,
    ) -> aremc::infer::CompletionScope {
        module.complete_values(&self.entry, self.sources(overlays), prefix)
    }
}

/// Frontend-only checking for callers that don't need Rust validation.
pub fn check_document(
    entry: &Path,
    overlays: &BTreeMap<PathBuf, String>,
) -> std::result::Result<CheckedProject, ProjectError> {
    DocumentProject::load(entry)?.check(overlays)
}

fn project_error(path: &Path, error: Box<dyn std::error::Error>) -> ProjectError {
    ProjectError {
        path: path.into(),
        source: fs::read_to_string(path).ok(),
        diagnostic: Diagnostic {
            span: Span { start: 0, end: 0 },
            message: error.to_string(),
        },
    }
}

/// Per-server scratch space for Rust checking. Cargo can reuse compiled
/// dependencies without writing to the project or sharing mutable inputs.
#[derive(Default)]
pub struct RustWorkspace {
    scratch: Option<tempfile::TempDir>,
}

impl RustWorkspace {
    pub fn check(
        &mut self,
        project: &DocumentProject,
        rust: &RustCheck,
    ) -> Result<Vec<RustDiagnostic>> {
        if self.scratch.is_none() {
            self.scratch = Some(tempfile::Builder::new().prefix("aremlsp-").tempdir()?);
        }
        let scratch = self.scratch.as_ref().expect("initialized scratch");
        // Keep generated inputs per invocation so another invocation cannot
        // change the source while a compiler process is reading it.
        let input = tempfile::tempdir_in(scratch.path())?;
        let path = input.path().join("editor.rs");
        atomic_write(&path, &rust.code)?;
        let standalone = Manifest {
            package: Package {
                name: "arem-standalone".into(),
                version: "0.1.0".into(),
                bundle: None,
            },
            workspace: None,
            dependencies: BTreeMap::new(),
            cargo: toml::Table::new(),
        };
        let empty = Resolution::default();
        let (root, project_manifest, resolution) = project.package.as_ref().map_or(
            (
                project.entry.parent().unwrap_or(Path::new(".")),
                &standalone,
                &empty,
            ),
            |package| {
                (
                    package.root.as_path(),
                    &package.manifest,
                    &package.resolution,
                )
            },
        );
        let mut usage = RustUsage::default();
        usage.observe(&rust.code, rust.uses_std);
        let dependencies = resolution.rust_dependencies(
            &usage,
            project_manifest.package.bundle.as_deref() == Some("Std"),
            false,
        )?;
        let (output, from_cargo) = if project.package.is_some() || !dependencies.crates.is_empty() {
            let manifest = input.path().join("Cargo.toml");
            cargo::write_manifest(
                &manifest,
                root,
                project_manifest,
                &dependencies.crates,
                cargo::Targets {
                    lib: Some("editor.rs"),
                    main: false,
                    tests: &[] as &[()],
                    editor: true,
                    ignore_default_run: false,
                },
            )?;
            let mut cargo = cargo::command(root, "check", &manifest, &scratch.path().join("build"));
            let cargo_lock = input.path().join("Cargo.lock");
            if dependencies.bundled_vendor && !project_manifest.has_cargo_dependency_sections() {
                let pinned = stdlib_vendor::configure(&mut cargo, scratch.path())?;
                cargo::seed_lock(&cargo_lock, &pinned)?;
            } else {
                cargo.arg("--offline");
                let integration = project
                    .package
                    .as_ref()
                    .is_some_and(|package| package.test_root.is_some());
                cargo::seed_lock(&cargo_lock, resolution.cargo_lock_for(integration))?;
            }
            let output = cargo
                .arg("--message-format=json")
                .output()
                .map_err(|error| format!("cannot run Cargo: {error}"))?;
            (output, true)
        } else {
            let output = aremc::rust_diagnostics::run_rustc(&path)
                .map_err(|error| format!("cannot run rustc: {error}"))?;
            (output, false)
        };
        let messages = if from_cargo {
            &output.stdout
        } else {
            &output.stderr
        };
        let mut diagnostics = Vec::new();
        for line in messages.split(|byte| *byte == b'\n') {
            let Ok(mut message) = serde_json::from_slice::<serde_json::Value>(line) else {
                continue;
            };
            let mut generated = Some(path.as_path());
            if from_cargo {
                if message["reason"] != "compiler-message" {
                    continue;
                }
                if message["target"]["src_path"].as_str().map(Path::new) != Some(&path) {
                    generated = None;
                }
                message = message["message"].take();
            }
            let Some(diagnostic) = RustDiagnostic::from_json(message, generated) else {
                continue;
            };
            if diagnostic.level != "error" || !diagnostic.has_spans() {
                continue;
            }
            diagnostics.push(diagnostic);
        }
        if !output.status.success() && diagnostics.is_empty() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let hint = if from_cargo && project.package.is_some() {
                "\nIf a dependency is missing from the cache, run `aremgo check`."
            } else {
                ""
            };
            return Err(format!(
                "Rust check failed ({}): {}{hint}",
                output.status,
                stderr.trim()
            )
            .into());
        }
        Ok(diagnostics)
    }
}
