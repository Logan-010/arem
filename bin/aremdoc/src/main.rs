use std::env;
use std::ffi::OsString;
use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

const HELP: &str = "aremdoc — generate HTML documentation for one Arem source module

Usage: aremdoc [OPTIONS] SOURCE.arem

Options:
  -o, --output DIR  Output directory (default: target/aremdoc)
  -h, --help        Print help
  -V, --version     Print version

Writes DIR/index.html, replacing an earlier generated page.
Uses leading (** ... *) documentation comments. Markdown, inferred types,
trait documentation, module discovery, and doctests are not implemented yet.";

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
    let mut output = PathBuf::from("target/aremdoc");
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
    let path = source.ok_or("missing source file; use --help for usage")?;
    if path.extension().is_none_or(|extension| extension != "arem") {
        return Err("source file must have an .arem extension".into());
    }
    let source = fs::read_to_string(&path)
        .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    let name = path.file_stem().unwrap().to_string_lossy();
    let html = aremdoc::render_module(&name, &source).map_err(|error| {
        let prefix = &source[..error.span.start];
        let line = prefix.bytes().filter(|byte| *byte == b'\n').count() + 1;
        let column = prefix.rsplit('\n').next().unwrap_or("").chars().count() + 1;
        format!("{}:{line}:{column}: {}", path.display(), error.message)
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
