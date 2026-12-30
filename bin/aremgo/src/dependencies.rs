use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::manifest::{Dependency, GitSpec, Manifest};
use crate::{Result, atomic_write, canonical};

const LOCK: &str = "Aremgo.lock";

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Lockfile {
    version: u32,
    pub(crate) cargo_lock: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    test_cargo_lock: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    members: BTreeMap<String, CargoLocks>,
    git: Vec<Pin>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct CargoLocks {
    cargo_lock: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    test_cargo_lock: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Pin {
    source: GitSpec,
    commit: String,
}

#[derive(Default)]
pub struct Resolution {
    locked: BTreeMap<GitSpec, String>,
    selected: BTreeMap<GitSpec, String>,
    pub(crate) cached_only: bool,
    pub cargo_lock: String,
    test_cargo_lock: Option<String>,
    member: Option<String>,
    members: BTreeMap<String, CargoLocks>,
    pub imports: BTreeMap<PathBuf, BTreeMap<String, PathBuf>>,
    rust_packages: BTreeMap<PathBuf, RustPackage>,
}

struct RustPackage {
    root: PathBuf,
    dependencies: toml::Table,
    checkout: Option<PathBuf>,
    direct: bool,
}

#[derive(Default)]
pub struct RustUsage {
    paths: BTreeSet<String>,
    uses_std: bool,
    unknown_paths: bool,
}

impl RustUsage {
    pub fn observe(&mut self, rust: &str, uses_std: bool) {
        if let Some(paths) = aremc::executable::rust_crate_paths(rust) {
            self.paths.extend(paths);
        } else {
            // Leave invalid emitted Rust to rustc rather than masking its diagnostic.
            self.unknown_paths = true;
        }
        self.uses_std |= uses_std;
    }

    fn references(&self, dependency: &str) -> bool {
        self.unknown_paths || self.paths.contains(&dependency.replace('-', "_"))
    }
}

pub struct RustDependencies {
    pub crates: BTreeMap<String, toml::Value>,
    pub bundled_vendor: bool,
}

impl Resolution {
    pub fn load(root: &Path) -> Result<Self> {
        Self::load_member(root, None)
    }

    pub fn load_member(root: &Path, member: Option<&str>) -> Result<Self> {
        let member = member.map(str::to_owned);
        let path = root.join(LOCK);
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == ErrorKind::NotFound => {
                return Ok(Self {
                    member,
                    ..Self::default()
                });
            }
            Err(error) => return Err(format!("{}: {error}", path.display()).into()),
        };
        let mut lock: Lockfile =
            toml::from_str(&text).map_err(|error| format!("{}: {error}", path.display()))?;
        if lock.version != 1 {
            return Err(format!(
                "{}: unsupported lockfile version {}",
                path.display(),
                lock.version
            )
            .into());
        }
        let mut locked = BTreeMap::new();
        for pin in lock.git {
            if !valid_commit(&pin.commit) || locked.insert(pin.source, pin.commit).is_some() {
                return Err(format!("{}: invalid or duplicate Git pin", path.display()).into());
            }
        }
        let cargo = if let Some(name) = &member {
            lock.members.remove(name).unwrap_or_default()
        } else {
            CargoLocks {
                cargo_lock: lock.cargo_lock,
                test_cargo_lock: lock.test_cargo_lock,
            }
        };
        Ok(Self {
            locked,
            cargo_lock: cargo.cargo_lock,
            test_cargo_lock: cargo.test_cargo_lock,
            member,
            members: lock.members,
            ..Self::default()
        })
    }

    pub fn save(self, root: &Path, cargo_lock: String) -> Result<()> {
        self.save_lock(root, cargo_lock, false)
    }

    pub fn cargo_lock_for(&self, testing: bool) -> &str {
        if testing || self.cargo_lock.is_empty() {
            self.test_cargo_lock.as_deref().unwrap_or(&self.cargo_lock)
        } else {
            &self.cargo_lock
        }
    }

    pub fn save_lock(mut self, root: &Path, cargo_lock: String, testing: bool) -> Result<()> {
        if testing {
            self.test_cargo_lock = (cargo_lock != self.cargo_lock).then_some(cargo_lock);
        } else {
            self.cargo_lock = cargo_lock;
        }
        if let Some(member) = self.member {
            self.members.insert(
                member,
                CargoLocks {
                    cargo_lock: std::mem::take(&mut self.cargo_lock),
                    test_cargo_lock: self.test_cargo_lock.take(),
                },
            );
            self.locked.append(&mut self.selected);
            self.selected = self.locked;
        }
        let lock = Lockfile {
            version: 1,
            cargo_lock: self.cargo_lock,
            test_cargo_lock: self.test_cargo_lock,
            members: self.members,
            git: self
                .selected
                .into_iter()
                .map(|(source, commit)| Pin { source, commit })
                .collect(),
        };
        let path = root.join(LOCK);
        let text = format!("# Generated by aremgo.\n{}", toml::to_string_pretty(&lock)?);
        atomic_write(&path, &text)
    }

    pub fn resolve(
        &mut self,
        root: &Path,
        source: PathBuf,
        manifest: &Manifest,
        cache: &Path,
    ) -> Result<()> {
        self.visit(root, source, manifest, cache, &mut Vec::new())
    }

    fn visit(
        &mut self,
        root: &Path,
        source: PathBuf,
        manifest: &Manifest,
        cache: &Path,
        stack: &mut Vec<PathBuf>,
    ) -> Result<()> {
        if stack.iter().any(|path| path == root) {
            let cycle = stack
                .iter()
                .map(PathBuf::as_path)
                .chain(std::iter::once(root))
                .map(|path| path.display().to_string())
                .collect::<Vec<_>>()
                .join(" -> ");
            return Err(format!("cyclic Arem dependency: {cycle}").into());
        }
        if self.imports.contains_key(&source) {
            return Ok(());
        }
        stack.push(root.into());
        let checkout = root
            .strip_prefix(cache)
            .ok()
            .and_then(|relative| relative.components().next())
            .map(|part| cache.join(part));
        self.rust_packages.insert(
            source.clone(),
            RustPackage {
                root: root.to_owned(),
                dependencies: manifest.cargo_dependencies().cloned().unwrap_or_default(),
                checkout: checkout.clone(),
                direct: stack.len() == 1 && manifest.package.bundle.is_none(),
            },
        );
        let mut imports = BTreeMap::new();
        for (alias, spec) in &manifest.dependencies {
            let dependency = match spec {
                Dependency::Git(spec) => self.checkout(spec, cache),
                Dependency::Path(spec) => canonical(&root.join(&spec.path)),
            }
            .map_err(|error| format!("{}: dependency `{alias}`: {error}", root.display()))?;
            if matches!(spec, Dependency::Path(_))
                && checkout
                    .as_ref()
                    .is_some_and(|checkout| !dependency.starts_with(checkout))
            {
                return Err(format!(
                    "{}: dependency `{alias}` leaves the Git checkout",
                    root.display()
                )
                .into());
            }
            let dependency_source = source_root(&dependency)?;
            if !self.imports.contains_key(&dependency_source) {
                let manifest = Manifest::load(&dependency)?;
                if manifest.package.bundle.is_some() {
                    return Err(format!(
                        "dependency `{alias}` is already provided by the compiler"
                    )
                    .into());
                }
                self.visit(
                    &dependency,
                    dependency_source.clone(),
                    &manifest,
                    cache,
                    stack,
                )?;
            }
            imports.insert(alias.clone(), dependency_source);
        }
        stack.pop();
        self.imports.insert(source, imports);
        Ok(())
    }

    pub fn rust_dependencies(
        &self,
        usage: &RustUsage,
        local_std: bool,
        vendor_snapshot: bool,
    ) -> Result<RustDependencies> {
        let mut crates = BTreeMap::new();
        for package in self.rust_packages.values() {
            package.merge(&mut crates, usage, vendor_snapshot)?;
        }
        let mut bundled_vendor = false;
        if usage.uses_std && !local_std {
            let path = PathBuf::from("bundled Std/Aremgo.toml");
            let manifest = Manifest::parse(aremc::stdlib::STD_MANIFEST, &path)?;
            let bundled = RustPackage {
                root: path,
                dependencies: manifest.cargo_dependencies().cloned().unwrap_or_default(),
                checkout: None,
                direct: false,
            };
            bundled.merge(&mut crates, usage, false)?;
            bundled_vendor = !crates.is_empty()
                && crates.iter().all(|(name, specification)| {
                    bundled.dependencies.get(name) == Some(specification)
                });
        }
        Ok(RustDependencies {
            crates,
            bundled_vendor,
        })
    }
}

impl RustPackage {
    fn merge(
        &self,
        crates: &mut BTreeMap<String, toml::Value>,
        usage: &RustUsage,
        include_all: bool,
    ) -> Result<()> {
        let root = &self.root;
        for (name, dependency) in &self.dependencies {
            let mut dependency = dependency.clone();
            let keep = dependency
                .as_table_mut()
                .and_then(|table| table.remove("arem-keep"))
                .map(|value| {
                    value.as_bool().ok_or_else(|| {
                        format!(
                            "{}: Rust dependency `{name}` arem-keep must be a boolean",
                            root.display()
                        )
                    })
                })
                .transpose()?
                .unwrap_or(false);
            if !include_all && !self.direct && !keep && !usage.references(name) {
                continue;
            }
            match &mut dependency {
                toml::Value::String(_) => {}
                toml::Value::Table(table) => {
                    if let Some(path) = table.get_mut("path") {
                        let relative = path.as_str().ok_or_else(|| format!(
                            "{}: Rust dependency `{name}` path must be a string", root.display()
                        ))?;
                        let absolute = canonical(&root.join(relative))?;
                        if self.checkout.as_ref().is_some_and(|checkout| !absolute.starts_with(checkout)) {
                            return Err(format!("{}: Rust dependency `{name}` path leaves the Git checkout", root.display()).into());
                        }
                        *path = toml::Value::String(absolute.to_str().ok_or("Rust dependency path must be UTF-8")?.into());
                    }
                }
                _ => return Err(format!("{}: Rust dependency `{name}` must be a version string or a Cargo dependency table", root.display()).into()),
            }
            if let Some(previous) = crates.get(name) {
                if previous != &dependency {
                    return Err(format!("{}: conflicting Rust dependency `{name}`; Arem packages must agree on the Cargo dependency declaration", root.display()).into());
                }
            } else {
                crates.insert(name.clone(), dependency);
            }
        }
        Ok(())
    }
}

impl Resolution {
    fn checkout(&mut self, spec: &GitSpec, cache: &Path) -> Result<PathBuf> {
        let pin = self.selected.get(spec).or_else(|| self.locked.get(spec));
        if let Some(commit) = pin {
            let checkout = cache.join(commit);
            if checkout.is_dir() {
                self.selected.insert(spec.clone(), commit.clone());
                return Ok(checkout);
            }
        }
        if self.cached_only {
            return Err(format!(
                "Git dependency `{}` is not cached; run `aremgo check` first",
                spec.git
            )
            .into());
        }
        let temporary = tempfile::tempdir_in(cache)?;
        let repo = temporary.path().join("checkout");
        let reference = pin.cloned().unwrap_or_else(|| spec.reference());
        git(
            cache,
            Command::new("git")
                .args(["clone", "--quiet", "--no-checkout", "--", &spec.git])
                .arg(&repo),
        )?;
        let revision = format!("{reference}^{{commit}}");
        let resolve = || {
            git(
                &repo,
                Command::new("git").args(["rev-parse", "--verify", "--end-of-options", &revision]),
            )
        };
        let commit = match resolve() {
            Ok(commit) => commit,
            Err(_) if pin.is_some() || spec.rev.is_some() => {
                git(
                    &repo,
                    Command::new("git").args([
                        "fetch",
                        "--quiet",
                        "--no-tags",
                        "--",
                        "origin",
                        &reference,
                    ]),
                )?;
                git(
                    &repo,
                    Command::new("git").args(["rev-parse", "--verify", "FETCH_HEAD^{commit}"]),
                )?
            }
            Err(error) => return Err(error),
        };
        if !valid_commit(&commit) {
            return Err(format!("Git did not return a full commit ID for `{reference}`").into());
        }
        if pin.is_some_and(|pin| *pin != commit) {
            return Err(
                format!("Git returned `{commit}` instead of locked commit `{reference}`").into(),
            );
        }
        let checkout = cache.join(&commit);
        if !checkout.is_dir() {
            git(
                &repo,
                Command::new("git").args(["checkout", "--quiet", "--detach", &commit]),
            )?;
            fs::rename(repo, &checkout)?;
        }
        self.selected.insert(spec.clone(), commit);
        Ok(checkout)
    }
}

pub fn source_root(root: &Path) -> Result<PathBuf> {
    let source = canonical(&root.join("src"))?;
    if !source.is_dir() || !source.starts_with(root) || source == root {
        return Err(format!(
            "{}: src must be a directory inside the package",
            root.display()
        )
        .into());
    }
    Ok(source)
}

fn valid_commit(commit: &str) -> bool {
    matches!(commit.len(), 40 | 64) && commit.bytes().all(|c| c.is_ascii_hexdigit())
}

fn git(dir: &Path, command: &mut Command) -> Result<String> {
    let output = command.current_dir(dir).output()?;
    if !output.status.success() {
        let subcommand = command
            .get_args()
            .next()
            .unwrap_or_default()
            .to_string_lossy();
        return Err(format!(
            "git {subcommand}: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )
        .into());
    }
    Ok(String::from_utf8(output.stdout)?.trim().into())
}
