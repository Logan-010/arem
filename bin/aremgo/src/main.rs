mod integration_tests;

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, ErrorKind};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, ExitStatus, Stdio};

use aremc::executable::RustCheck;
use aremc::project::{CheckedProject, Sources, check_library, check_source_library, check_sources};
use aremc::rust_diagnostics::RustDiagnostic;
use aremgo::dependencies::{Resolution, RustUsage, source_root};
use aremgo::manifest::{MANIFEST, Manifest, discover, valid_package_name};
use aremgo::workspace::Workspace;
use aremgo::{Result, atomic_write, canonical, cargo, read, stdlib_vendor};

const USAGE: &str = "usage: aremgo new <path> | <check|build|run|test|vendor> \
    [-p <package> ... | --workspace] [--release] [-- <args>...]";

fn main() -> ExitCode {
    match execute() {
        Ok(code) => code,
        Err(error) => {
            eprintln!("aremgo: {error}");
            ExitCode::FAILURE
        }
    }
}

fn execute() -> Result<ExitCode> {
    let mut args = env::args_os().skip(1);
    match args.next().as_deref().and_then(|arg| arg.to_str()) {
        Some("-h" | "--help") => {
            println!("{USAGE}");
            Ok(ExitCode::SUCCESS)
        }
        Some("new") => {
            let path = args.next().filter(|_| args.next().is_none()).ok_or(USAGE)?;
            scaffold(Path::new(&path))?;
            Ok(ExitCode::SUCCESS)
        }
        Some(command @ ("check" | "build" | "run" | "test" | "vendor")) => {
            let options = Options::parse(command, args)?;
            let project = discover(&canonical(&env::current_dir()?)?)?;
            let workspace = Workspace::find(&project)?;
            let selected = if let Some(workspace) = &workspace {
                workspace.select(&project, &options.packages, options.workspace)?
            } else {
                let manifest = Manifest::load(&project)?;
                if options
                    .packages
                    .iter()
                    .any(|name| name != &manifest.package.name)
                {
                    return Err(format!(
                        "{}: no selected package named in this project",
                        project.display()
                    )
                    .into());
                }
                vec![project]
            };
            if matches!(command, "run" | "vendor") && selected.len() != 1 {
                return Err(
                    format!("aremgo {command} requires one package; select it with -p").into(),
                );
            }
            for root in selected {
                let status = project_command(&root, workspace.as_ref(), command, &options)?;
                if status != ExitCode::SUCCESS {
                    return Ok(status);
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        _ => Err(USAGE.into()),
    }
}

#[derive(Default)]
struct Options {
    packages: Vec<String>,
    workspace: bool,
    release: bool,
    args: Vec<OsString>,
}

impl Options {
    fn parse(command: &str, mut args: impl Iterator<Item = OsString>) -> Result<Self> {
        let mut options = Self::default();
        while let Some(arg) = args.next() {
            let word = arg.to_str().ok_or(USAGE)?;
            match word {
                "--" if matches!(command, "run" | "test") => {
                    options.args.extend(args);
                    break;
                }
                "-p" | "--package" => {
                    options.packages.push(
                        args.next()
                            .and_then(|arg| arg.into_string().ok())
                            .filter(|name| valid_package_name(name))
                            .ok_or(USAGE)?,
                    );
                }
                "--workspace" => options.workspace = true,
                "--release" if command != "vendor" => options.release = true,
                _ => return Err(USAGE.into()),
            }
        }
        if options.workspace && !options.packages.is_empty() {
            return Err("--workspace cannot be combined with -p".into());
        }
        Ok(options)
    }
}

fn scaffold(root: &Path) -> Result<()> {
    let name = root
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| valid_package_name(name))
        .ok_or("project directory name must be a valid Cargo package name")?;
    let parent = root
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let staging = tempfile::tempdir_in(parent)?;
    fs::create_dir(staging.path().join("src"))?;
    fs::write(
        staging.path().join(MANIFEST),
        format!(
            "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\n\n[dependencies]\n\n[cargo.dependencies]\n"
        ),
    )?;
    fs::write(
        staging.path().join("src/Main.arem"),
        "open Std.IO (print_line_or_panic)\n\nlet main = print_line_or_panic \"Hello, Arem!\"\n",
    )?;
    fs::write(staging.path().join(".gitignore"), "/target/\n")?;
    fs::create_dir(root).map_err(|error| format!("cannot create {}: {error}", root.display()))?;
    for file in [MANIFEST, "src", ".gitignore"] {
        fs::rename(staging.path().join(file), root.join(file))
            .map_err(|error| format!("cannot install {file} in {}: {error}", root.display()))?;
    }
    Ok(())
}

fn project_command(
    root: &Path,
    workspace: Option<&Workspace>,
    command: &str,
    options: &Options,
) -> Result<ExitCode> {
    let lock_root = workspace.map_or(root, |workspace| workspace.root.as_path());
    let state = make_directory(&make_directory(&lock_root.join("target"))?.join("aremgo"))?;
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(state.join("build.lock"))?;
    lock.lock()?;
    let manifest = Manifest::load(root)?;
    let source = source_root(root)?;
    let bundle = manifest.package.bundle.as_deref();
    if bundle.is_some() && command == "run" {
        return Err("cannot run a library project".into());
    }
    let testing = command == "test";
    let vendoring = command == "vendor";
    let cache = make_directory(&state.join("git"))?;
    let mut resolution =
        Resolution::load_member(lock_root, workspace.map(|_| manifest.package.name.as_str()))?;
    resolution.resolve(root, source.clone(), &manifest, &cache)?;
    let sources = Sources {
        source_root: Some(&source),
        imports: Some(&resolution.imports),
        bundle,
        ..Sources::default()
    };
    let mut usage = RustUsage::default();
    let mut integrations = if testing || vendoring {
        integration_tests::compile(root, sources, &mut usage)?
    } else {
        Vec::new()
    };
    let entry = source.join("Main.arem");
    let library = bundle.is_some() || !entry.try_exists()?;
    let run_target = if command == "run" {
        let default = manifest
            .cargo
            .get("package")
            .and_then(|package| package.get("default-run"))
            .and_then(toml::Value::as_str);
        let native = manifest.cargo.get("bin").and_then(toml::Value::as_array);
        Some(match (default, library, native.map(Vec::as_slice)) {
            (Some(name), _, _) => name,
            (None, false, _) => &manifest.package.name,
            (None, true, Some([bin])) => bin
                .get("name")
                .and_then(toml::Value::as_str)
                .ok_or("expected a name for the `cargo.bin` target")?,
            (None, true, Some(bins)) if !bins.is_empty() => {
                return Err(
                    "multiple Rust binaries; set `default-run` in `[cargo.package]`".into(),
                );
            }
            _ => return Err("cannot run a library project".into()),
        })
    } else {
        None
    };
    let native_targets = ["lib", "bin", "example", "test", "bench"]
        .into_iter()
        .any(|key| manifest.cargo.contains_key(key));
    let checked = if let Some(tier) = bundle {
        Some(check_library(&source, tier)?)
    } else if library {
        let checked = check_source_library(&source, sources)?;
        if checked.is_none() && integrations.is_empty() && !native_targets {
            return Err(format!("{}: no .arem sources in src", root.display()).into());
        }
        checked
    } else {
        let entry = canonical(&entry)?;
        if !entry.starts_with(&source) {
            return Err("src/Main.arem resolves outside the source root".into());
        }
        Some(check_sources(&entry, sources, true)?)
    };
    let local_std = bundle == Some("Std");
    let raw_test_library = testing && manifest.cargo.contains_key("lib");
    if raw_test_library && let Some(checked) = &checked {
        let code = aremc::executable::emit_rust_tests(checked, &source)?;
        usage.observe(&code, checked.project.uses_std());
        integrations.push((
            integration_tests::CargoTest {
                name: "__arem_unit_tests".into(),
                path: "integration-tests/__arem_unit_tests.rs".into(),
            },
            code,
        ));
    }
    let (file, lib, rust) = if raw_test_library || (checked.is_none() && native_targets) {
        (
            None,
            None,
            RustCheck {
                code: String::new(),
                origins: Vec::new(),
                uses_std: false,
            },
        )
    } else if testing || vendoring {
        let rust = checked
            .as_ref()
            .filter(|_| testing || !local_std)
            .map(|checked| aremc::executable::emit_rust_tests(checked, &source))
            .transpose()?
            .unwrap_or_default();
        (
            Some("unit_tests.rs"),
            Some("src/unit_tests.rs"),
            RustCheck {
                code: rust,
                origins: Vec::new(),
                uses_std: checked
                    .as_ref()
                    .is_some_and(|checked| checked.project.uses_std()),
            },
        )
    } else {
        let checked = checked.as_ref().expect("builds have an entry module");
        if library {
            (
                Some("library.rs"),
                Some("src/library.rs"),
                aremc::executable::emit_mapped_rust_check(checked)?,
            )
        } else {
            (
                Some("main.rs"),
                None,
                aremc::executable::emit_mapped_rust_main(checked)?,
            )
        }
    };
    if let Some(checked) = &checked {
        usage.observe(&rust.code, rust.uses_std);
        if vendoring && !local_std {
            let entry = aremc::executable::emit_rust_check(checked)?;
            usage.observe(&entry, rust.uses_std);
        }
    }
    let dependencies = resolution.rust_dependencies(&usage, local_std, vendoring && local_std)?;
    let bundled_vendor = dependencies.bundled_vendor && !manifest.has_cargo_dependency_sections();
    if vendoring {
        // Cargo vendor works from a manifest and lockfile; it need not build Rust.
        let staging = tempfile::tempdir_in(&state)?;
        let cargo_manifest = staging.path().join("Cargo.toml");
        let cargo_lock = staging.path().join("Cargo.lock");
        cargo::write_manifest(
            &cargo_manifest,
            root,
            &manifest,
            &dependencies.crates,
            cargo::Targets {
                lib: (!manifest.cargo.contains_key("lib")).then_some("lib.rs"),
                main: false,
                tests: &[] as &[()],
                editor: false,
                ignore_default_run: true,
            },
        )?;
        atomic_write(&staging.path().join("lib.rs"), "")?;
        let mut cargo = cargo::vendor(root, &cargo_manifest);
        if bundled_vendor {
            let lock = stdlib_vendor::configure(&mut cargo, &state)?;
            cargo.arg("--respect-source-config");
            cargo::seed_lock(&cargo_lock, &lock)?;
        } else {
            cargo::seed_lock(&cargo_lock, resolution.cargo_lock_for(false))?;
        }
        let status = cargo.status()?;
        if status.success() {
            resolution.save(lock_root, read(&cargo_lock)?)?;
        }
        return Ok(exit_code(status));
    }

    let member_state = if workspace.is_some() {
        make_directory(&make_directory(&state.join("members"))?.join(&manifest.package.name))?
    } else {
        state.clone()
    };
    let generated = make_directory(&member_state.join("cargo"))?;
    let generated_source = make_directory(&generated.join("src"))?;
    let cargo_manifest = generated.join("Cargo.toml");
    cargo::write_manifest(
        &cargo_manifest,
        root,
        &manifest,
        &dependencies.crates,
        cargo::Targets {
            lib,
            main: file == Some("main.rs"),
            tests: &integrations
                .iter()
                .map(|(target, _)| target)
                .collect::<Vec<_>>(),
            editor: false,
            ignore_default_run: testing,
        },
    )?;
    let generated_entry = file.map(|file| generated_source.join(file));
    if let Some(path) = &generated_entry {
        atomic_write(path, &rust.code)?;
    }
    if !integrations.is_empty() {
        make_directory(&generated.join("integration-tests"))?;
        for (target, rust) in &integrations {
            atomic_write(&generated.join(&target.path), rust)?;
        }
    }
    let cargo_lock = generated.join("Cargo.lock");
    let mut cargo = cargo::command(
        root,
        if command == "run" { "build" } else { command },
        &cargo_manifest,
        &state.join("build"),
    );
    if options.release {
        cargo.arg("--release");
    }
    if let Some(target) = run_target {
        cargo.arg("--bin").arg(target);
    }
    if bundled_vendor {
        let lock = stdlib_vendor::configure(&mut cargo, &state)?;
        cargo::seed_lock(&cargo_lock, &lock)?;
    } else {
        if local_std {
            cargo.arg("--offline");
        }
        cargo::seed_lock(&cargo_lock, resolution.cargo_lock_for(testing))?;
    }
    if testing {
        cargo.arg("--no-run");
    }
    cargo.arg("--message-format=json").stdout(Stdio::piped());
    let (status, executables) = build_executables(
        &mut cargo,
        run_target,
        testing,
        checked
            .as_ref()
            .zip(generated_entry.as_deref())
            .map(|(checked, path)| (checked, &rust, path)),
    )?;
    if !status.success() {
        return Ok(exit_code(status));
    }
    // Std's committed lock pins the complete distribution snapshot. Only `vendor`
    // updates it; this build/test target's pruned Cargo lock lives under target/.
    if !local_std {
        resolution.save_lock(lock_root, read(&cargo_lock)?, testing)?;
    }
    if !testing && run_target.is_none() {
        return Ok(ExitCode::SUCCESS);
    }
    if run_target.is_some() && executables.is_empty() {
        return Err("Cargo did not report the built executable".into());
    }
    if testing {
        if !native_targets && executables.len() != integrations.len() + 1 {
            return Err("Cargo did not report all Arem test executables".into());
        }
        // Keep this invocation's binaries available while other commands build.
        // Release the lock before running tests, which may invoke aremgo themselves.
        let snapshots = tempfile::tempdir_in(&state)?;
        let executables = executables
            .into_iter()
            .map(|path| {
                let snapshot = snapshots
                    .path()
                    .join(path.file_name().expect("Cargo executable name"));
                if fs::hard_link(&path, &snapshot).is_err() {
                    fs::copy(&path, &snapshot)?;
                }
                Ok((path, snapshot))
            })
            .collect::<Result<Vec<_>>>()?;
        drop(lock);
        for (path, executable) in executables {
            eprintln!("     Running {}", path.display());
            let status = Command::new(&executable)
                .args(&options.args)
                .current_dir(root)
                .status()
                .map_err(|error| format!("cannot run {}: {error}", path.display()))?;
            if !status.success() {
                return Ok(exit_code(status));
            }
        }
    } else if let Some(executable) = executables.first() {
        let mut child = Command::new(executable)
            .args(&options.args)
            .current_dir(root)
            .spawn()
            .map_err(|error| format!("cannot run {}: {error}", executable.display()))?;
        drop(lock);
        return Ok(exit_code(child.wait()?));
    }
    Ok(ExitCode::SUCCESS)
}

fn build_executables(
    cargo: &mut Command,
    run_target: Option<&str>,
    testing: bool,
    mapped: Option<(&CheckedProject, &RustCheck, &Path)>,
) -> Result<(ExitStatus, Vec<PathBuf>)> {
    let mut child = cargo
        .spawn()
        .map_err(|error| format!("cannot run Cargo: {error}"))?;
    let stdout = child.stdout.take().expect("Cargo stdout is piped");
    let read_messages = || -> Result<Vec<PathBuf>> {
        let mut executables = BTreeMap::new();
        let mut reported = BTreeSet::new();
        for line in BufReader::new(stdout).lines() {
            let line = line?;
            let Ok(mut message) = serde_json::from_str::<serde_json::Value>(&line) else {
                continue;
            };
            if message["reason"] == "compiler-message" {
                let target = message["target"]["src_path"].as_str().map(Path::new);
                if let Some((checked, rust, generated)) = mapped
                    && target == Some(generated)
                    && let Some(diagnostic) =
                        RustDiagnostic::from_json(message["message"].clone(), Some(generated))
                    && diagnostic.level == "error"
                    && let Some(mapped) = diagnostic.map(rust, checked)
                {
                    let rendered = mapped.render(checked, diagnostic.code.as_ref());
                    if !reported.contains(&rendered) {
                        eprintln!("{rendered}");
                        reported.insert(rendered);
                    }
                } else if let Some(rendered) = message["message"]["rendered"].take().as_str() {
                    eprint!("{rendered}");
                }
            } else if message["reason"] == "compiler-artifact"
                && let Some(target) = message["target"]["name"].as_str()
                && let Some(path) = message["executable"].as_str()
            {
                let kind = &message["target"]["kind"][0];
                if testing
                    && message["profile"]["test"] == true
                    && matches!(kind.as_str(), Some("lib" | "test" | "bin" | "example"))
                {
                    executables.insert((kind == "test", path.to_owned()), PathBuf::from(path));
                } else if !testing && kind == "bin" && run_target == Some(target) {
                    executables.insert((false, path.to_owned()), PathBuf::from(path));
                }
            }
        }
        Ok(executables.into_values().collect())
    };
    let executable = read_messages();
    let status = child.wait()?;
    Ok((status, executable?))
}

fn exit_code(status: ExitStatus) -> ExitCode {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(signal) = status.signal() {
            return ExitCode::from(u8::try_from(128 + signal).unwrap_or(1));
        }
    }
    ExitCode::from(
        status
            .code()
            .and_then(|code| u8::try_from(code).ok())
            .unwrap_or(1),
    )
}

fn make_directory(path: &Path) -> Result<PathBuf> {
    match fs::create_dir(path) {
        Ok(()) => {}
        Err(error)
            if error.kind() == ErrorKind::AlreadyExists && fs::symlink_metadata(path)?.is_dir() => {
        }
        Err(error) => return Err(format!("{}: {error}", path.display()).into()),
    }
    Ok(path.to_owned())
}
