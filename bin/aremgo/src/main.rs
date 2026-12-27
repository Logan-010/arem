mod integration_tests;

use std::collections::BTreeMap;
use std::env;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, ErrorKind};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, ExitStatus, Stdio};

use aremc::project::{Sources, check_library, check_sources};
use aremgo::dependencies::{Resolution, source_root};
use aremgo::manifest::{MANIFEST, Manifest, discover, valid_package_name};
use aremgo::{Result, atomic_write, canonical, cargo, read, stdlib_vendor};

const USAGE: &str =
    "usage: aremgo new <path> | check | build | run [-- <args>...] | test [-- <args>...] | vendor";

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
            let trailing: Vec<_> = args.collect();
            let program_args = match (command, trailing.split_first()) {
                (_, None) => &[][..],
                ("run" | "test", Some((separator, args))) if separator == "--" => args,
                _ => return Err(USAGE.into()),
            };
            let root = discover(&canonical(&env::current_dir()?)?)?;
            project_command(&root, command, program_args)
        }
        _ => Err(USAGE.into()),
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
            "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\n\n[dependencies]\n\n[rust-dependencies]\n"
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

fn project_command(root: &Path, command: &str, args: &[OsString]) -> Result<ExitCode> {
    let state = make_directory(&make_directory(&root.join("target"))?.join("aremgo"))?;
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
    let mut resolution = Resolution::load(root)?;
    resolution.resolve(root, source.clone(), &manifest, &cache)?;
    let sources = Sources {
        source_root: Some(&source),
        imports: Some(&resolution.imports),
        bundle,
        ..Sources::default()
    };
    let (integrations, mut uses_std) = if testing || vendoring {
        integration_tests::compile(root, sources)?
    } else {
        (Vec::new(), false)
    };
    let entry = source.join("Main.arem");
    let checked = if let Some(tier) = bundle {
        Some(check_library(&source, tier)?)
    } else if (testing || vendoring) && !integrations.is_empty() && !entry.try_exists()? {
        None
    } else {
        let entry = canonical(&entry)?;
        if !entry.starts_with(&source) {
            return Err("src/Main.arem resolves outside the source root".into());
        }
        Some(check_sources(&entry, sources, true)?)
    };
    uses_std |= checked
        .as_ref()
        .is_some_and(|checked| checked.project.uses_std());
    let bundled_vendor = uses_std && bundle != Some("Std") && resolution.include_std()?;
    if vendoring {
        // Cargo vendor works from a manifest and lockfile; it need not build Rust.
        let staging = tempfile::tempdir_in(&state)?;
        let cargo_manifest = staging.path().join("Cargo.toml");
        let cargo_lock = staging.path().join("Cargo.lock");
        cargo::write_manifest(
            &cargo_manifest,
            &manifest.package,
            &resolution.rust,
            Some("lib.rs"),
            &[] as &[()],
        )?;
        atomic_write(&staging.path().join("lib.rs"), "")?;
        let mut cargo = cargo::vendor(root, &cargo_manifest);
        if bundled_vendor {
            let lock = stdlib_vendor::configure(&mut cargo, &state)?;
            cargo.arg("--respect-source-config");
            cargo::seed_lock(&cargo_lock, &lock)?;
        } else {
            cargo::seed_lock(&cargo_lock, &resolution.cargo_lock)?;
        }
        let status = cargo.status()?;
        if status.success() {
            resolution.save(root, read(&cargo_lock)?)?;
        }
        return Ok(exit_code(status));
    }
    let (file, lib, rust) = if testing {
        let rust = checked
            .as_ref()
            .map(|checked| aremc::executable::emit_rust_tests(checked, &source))
            .transpose()?
            .unwrap_or_default();
        ("unit_tests.rs", Some("src/unit_tests.rs"), rust)
    } else {
        let checked = checked.as_ref().expect("builds have an entry module");
        if bundle.is_some() {
            (
                "library.rs",
                Some("src/library.rs"),
                aremc::executable::emit_rust_check(checked)?,
            )
        } else {
            ("main.rs", None, aremc::executable::emit_rust_bin(checked)?)
        }
    };

    let generated = make_directory(&state.join("cargo"))?;
    let generated_source = make_directory(&generated.join("src"))?;
    let cargo_manifest = generated.join("Cargo.toml");
    cargo::write_manifest(
        &cargo_manifest,
        &manifest.package,
        &resolution.rust,
        lib,
        &integrations
            .iter()
            .map(|(target, _)| target)
            .collect::<Vec<_>>(),
    )?;
    atomic_write(&generated_source.join(file), &rust)?;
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
    if bundled_vendor {
        let lock = stdlib_vendor::configure(&mut cargo, &state)?;
        cargo::seed_lock(&cargo_lock, &lock)?;
    } else {
        if bundle == Some("Std") {
            cargo.arg("--offline");
        }
        cargo::seed_lock(&cargo_lock, &resolution.cargo_lock)?;
    }
    if testing {
        cargo.arg("--no-run");
    }
    let execute = matches!(command, "run" | "test");
    let (status, executables) = if execute {
        cargo
            .arg("--message-format=json-render-diagnostics")
            .stdout(Stdio::piped());
        build_executables(&mut cargo, &manifest.package.name, testing)?
    } else {
        (
            cargo
                .status()
                .map_err(|error| format!("cannot run Cargo: {error}"))?,
            Vec::new(),
        )
    };
    if !status.success() {
        return Ok(exit_code(status));
    }
    resolution.save(root, read(&cargo_lock)?)?;
    if execute && executables.is_empty() {
        return Err("Cargo did not report the built executable".into());
    }
    if testing {
        if executables.len() != integrations.len() + 1 {
            return Err("Cargo did not report all test executables".into());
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
                .args(args)
                .current_dir(root)
                .status()
                .map_err(|error| format!("cannot run {}: {error}", path.display()))?;
            if !status.success() {
                return Ok(exit_code(status));
            }
        }
    } else if let Some(executable) = executables.first() {
        let mut child = Command::new(executable)
            .args(args)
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
    name: &str,
    testing: bool,
) -> Result<(ExitStatus, Vec<PathBuf>)> {
    let mut child = cargo
        .spawn()
        .map_err(|error| format!("cannot run Cargo: {error}"))?;
    let stdout = child.stdout.take().expect("Cargo stdout is piped");
    let read_messages = || -> Result<Vec<PathBuf>> {
        let mut executables = BTreeMap::new();
        for line in BufReader::new(stdout).lines() {
            let line = line?;
            if let Ok(message) = serde_json::from_str::<serde_json::Value>(&line)
                && message["reason"] == "compiler-artifact"
                && let Some(target) = message["target"]["name"].as_str()
                && let Some(path) = message["executable"].as_str()
            {
                let kind = &message["target"]["kind"][0];
                if testing
                    && message["profile"]["test"] == true
                    && (kind == "lib" || kind == "test")
                {
                    executables.insert((kind == "test", target.to_owned()), PathBuf::from(path));
                } else if !testing && kind == "bin" && target == name {
                    executables.insert((false, target.to_owned()), PathBuf::from(path));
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
