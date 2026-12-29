use std::env;
use std::ffi::OsString;
use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

const HELP: &str = "aremdoc — generate HTML documentation for one Arem source module

Usage: aremdoc [OPTIONS] SOURCE.arem
       aremdoc --core MODULE [OPTIONS]
       aremdoc --std MODULE [OPTIONS]
       aremdoc --alloc MODULE [OPTIONS]

Options:
      --core MODULE Document a bundled module (for example Core.Cmp)
      --std MODULE  Document a hosted module (for example Std.IO)
      --alloc MODULE Document a portable allocation-backed module (for example Alloc.List)
      --infer       Include checked types and trait constraints
      --source-root DIR  Import root for --infer with a source file
  -o, --output DIR  Output directory (default: target/aremdoc)
  -h, --help        Print help
  -V, --version     Print version

Writes DIR/index.html, replacing an earlier generated page.
Uses leading (** ... *) documentation comments. --infer checks dependencies
without executing code; syntax-only documentation remains the default. Documents
bindings, types, fields, traits, implementations, and foreign interfaces.
Comments support Markdown and local links via `[label](arem:Name)`.
Opaque representations stay hidden. Multi-module pages and doctests are not
implemented yet.";

fn main() -> ExitCode {
    match run(env::args_os().skip(1)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("aremdoc: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run(arguments: impl Iterator<Item = OsString>) -> Result<(), String> {
    let mut arguments = arguments;
    let mut source = None;
    let mut core = None;
    let mut output = PathBuf::from("target/aremdoc");
    let mut infer = false;
    let mut source_root = None;
    let mut positional_only = false;
    while let Some(argument) = arguments.next() {
        if !positional_only {
            if argument == "--" {
                positional_only = true;
                continue;
            }
            if argument == "--help" || argument == "-h" {
                println!("{HELP}");
                return Ok(());
            }
            if argument == "--version" || argument == "-V" {
                println!("aremdoc {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            if argument == "--infer" {
                infer = true;
                continue;
            }
            if argument == "--source-root" {
                let value = arguments
                    .next()
                    .ok_or("expected a directory after --source-root")?;
                if value.to_string_lossy().starts_with('-') {
                    return Err("expected a directory after --source-root (use ./ for names starting with '-')".into());
                }
                if source_root.replace(PathBuf::from(value)).is_some() {
                    return Err("expected exactly one --source-root".into());
                }
                continue;
            }
            if argument == "--output" || argument == "-o" {
                let value = arguments
                    .next()
                    .ok_or("expected a directory after --output")?;
                if value.to_string_lossy().starts_with('-') {
                    return Err(
                        "expected a directory after --output (use ./ for names starting with '-')"
                            .into(),
                    );
                }
                output = PathBuf::from(value);
                continue;
            }
            if argument == "--core" || argument == "--alloc" || argument == "--std" {
                let prefix = if argument == "--core" {
                    "Core"
                } else if argument == "--alloc" {
                    "Alloc"
                } else {
                    "Std"
                };
                let value = arguments
                    .next()
                    .ok_or_else(|| format!("expected a module name after {argument:?}"))?;
                let value = value
                    .into_string()
                    .map_err(|_| "bundled module names must be UTF-8")?;
                if value.starts_with('-') {
                    return Err(format!("expected a module name after {argument:?}"));
                }
                if value.split('.').next() != Some(prefix) {
                    return Err(format!("unknown {prefix} module `{value}`"));
                }
                if core.replace(value).is_some() {
                    return Err("expected exactly one bundled module".into());
                }
                continue;
            }
            if argument.to_string_lossy().starts_with('-') {
                return Err(format!(
                    "unknown option {}; use --help for usage",
                    argument.to_string_lossy()
                ));
            }
        }
        if source.replace(PathBuf::from(argument)).is_some() {
            return Err("expected exactly one source file".into());
        }
    }
    if source_root.is_some() && (!infer || core.is_some()) {
        return Err(
            "--source-root requires --infer with a source file, not a bundled module".into(),
        );
    }
    let mut checked = None;
    let (name, source, label) = match (source, core) {
        (Some(_), Some(_)) => return Err("choose a source file or --core MODULE, not both".into()),
        (None, None) => {
            return Err("missing source file or --core MODULE; use --help for usage".into());
        }
        (None, Some(name)) => {
            let parts: Vec<_> = name.split('.').map(str::to_owned).collect();
            let module = aremc::stdlib::find(&parts)
                .ok_or_else(|| format!("unknown bundled module `{name}`"))?;
            if infer {
                checked =
                    Some(aremc::project::check_bundled(&parts).map_err(|error| error.to_string())?);
            }
            (name, module.source.to_owned(), module.path.to_owned())
        }
        (Some(path), None) => {
            if path.extension().is_none_or(|extension| extension != "arem") {
                return Err("source file must have an .arem extension".into());
            }
            let source = if infer {
                let project = aremc::project::check_file(&path, source_root.as_deref())
                    .map_err(|error| error.to_string())?;
                let source = project.project.modules[&project.project.entry]
                    .source
                    .clone();
                checked = Some(project);
                source
            } else {
                fs::read_to_string(&path)
                    .map_err(|error| format!("cannot read {}: {error}", path.display()))?
            };
            (
                path.file_stem().unwrap().to_string_lossy().into_owned(),
                source,
                path.display().to_string(),
            )
        }
    };
    let rendered = if let Some(project) = &checked {
        aremdoc::render_checked_module(&name, project)
    } else {
        aremdoc::render_module(&name, &source)
    };
    let html = rendered.map_err(|error| {
        let prefix = &source[..error.span.start];
        let line = prefix.bytes().filter(|byte| *byte == b'\n').count() + 1;
        let column = prefix.rsplit('\n').next().unwrap_or("").chars().count() + 1;
        format!("{label}:{line}:{column}: {}", error.message)
    })?;
    // Validate the entire source before creating or changing output files.
    fs::create_dir_all(&output)
        .map_err(|error| format!("cannot create {}: {error}", output.display()))?;
    let index = output.join("index.html");
    fs::write(&index, html)
        .map_err(|error| format!("cannot write {}: {error}", index.display()))?;
    println!("Generated {}", index.display());
    Ok(())
}
