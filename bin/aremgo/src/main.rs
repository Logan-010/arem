mod dependencies;
mod integration_tests;
mod manifest;

use std::collections::BTreeMap;
use std::env;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, ExitStatus, Stdio};

use dependencies::{Resolution, source_root};
use manifest::{MANIFEST, Manifest, discover, valid_package_name};
use serde::Serialize;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const USAGE: &str =
    "usage: aremgo new <path> | check | build | run [-- <args>...] | test [-- <args>...]";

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
        Some(command @ ("check" | "build" | "run" | "test")) => {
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
    let testing = command == "test";
    let cache = make_directory(&state.join("git"))?;
    let mut resolution = Resolution::load(root)?;
    resolution.resolve(root, source.clone(), &manifest, &cache)?;
    let integrations = if testing {
        integration_tests::compile(root, &source, &resolution.imports)?
    } else {
        Vec::new()
    };
    let entry = source.join("Main.arem");
    let rust = if testing && !integrations.is_empty() && !entry.try_exists()? {
        String::new()
    } else {
        let entry = canonical(&entry)?;
        if !entry.starts_with(&source) {
            return Err("src/Main.arem resolves outside the source root".into());
        }
        let checked = aremc::project::check_package(&entry, &source, &resolution.imports)?;
        if testing {
            aremc::executable::emit_rust_tests(&checked, &source)?
        } else {
            aremc::executable::emit_rust_bin(&checked)?
        }
    };

    #[derive(Serialize)]
    struct CargoManifest<'a> {
        package: CargoPackage<'a>,
        dependencies: &'a BTreeMap<String, toml::Value>,
        workspace: toml::Table,
        lib: Option<CargoLib>,
        #[serde(rename = "test", skip_serializing_if = "Vec::is_empty")]
        tests: Vec<&'a integration_tests::CargoTest>,
    }

    #[derive(Serialize)]
    struct CargoPackage<'a> {
        name: &'a str,
        version: &'a str,
        edition: &'static str,
        publish: bool,
        autobins: bool,
    }

    #[derive(Serialize)]
    struct CargoLib {
        path: &'static str,
        doctest: bool,
    }

    let generated = make_directory(&state.join("cargo"))?;
    let generated_source = make_directory(&generated.join("src"))?;
    let cargo_manifest = generated.join("Cargo.toml");
    atomic_write(
        &cargo_manifest,
        &toml::to_string_pretty(&CargoManifest {
            package: CargoPackage {
                name: &manifest.package.name,
                version: &manifest.package.version,
                edition: "2024",
                publish: false,
                autobins: !testing,
            },
            dependencies: &resolution.rust,
            workspace: toml::Table::new(),
            lib: testing.then_some(CargoLib {
                path: "src/unit_tests.rs",
                doctest: false,
            }),
            tests: integrations.iter().map(|(target, _)| target).collect(),
        })?,
    )?;
    atomic_write(
        &generated_source.join(if testing { "unit_tests.rs" } else { "main.rs" }),
        &rust,
    )?;
    if !integrations.is_empty() {
        make_directory(&generated.join("integration-tests"))?;
        for (target, rust) in &integrations {
            atomic_write(&generated.join(&target.path), rust)?;
        }
    }
    let cargo_lock = generated.join("Cargo.lock");
    if resolution.cargo_lock.is_empty() {
        match fs::remove_file(&cargo_lock) {
            Ok(()) => {}
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    } else {
        atomic_write(&cargo_lock, &resolution.cargo_lock)?;
    }

    let mut cargo = Command::new(env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
    cargo
        .current_dir(root)
        .arg(if command == "run" { "build" } else { command })
        .arg("--manifest-path")
        .arg(cargo_manifest)
        .arg("--target-dir")
        .arg(state.join("build"));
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

pub(crate) fn canonical(path: &Path) -> Result<PathBuf> {
    fs::canonicalize(path).map_err(|error| format!("{}: {error}", path.display()).into())
}

pub(crate) fn read(path: &Path) -> Result<String> {
    fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()).into())
}

pub(crate) fn atomic_write(path: &Path, contents: &str) -> Result<()> {
    // Preserve timestamps for Cargo's incremental builds.
    if fs::read_to_string(path).ok().as_deref() == Some(contents) {
        return Ok(());
    }
    let mut file = tempfile::NamedTempFile::new_in(path.parent().expect("output has a parent"))?;
    file.write_all(contents.as_bytes())?;
    file.persist(path)
        .map_err(|error| format!("{}: {error}", path.display()))?;
    Ok(())
}
