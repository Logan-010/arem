use std::env;
use std::ffi::OsString;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;

use aremc::diagnostic::Diagnostic;
use aremc::project::CheckedProject;
use aremc::rust_diagnostics::{RustDiagnostic, run_rustc};

const HELP: &str = "aremc — Arem compiler (initial native Rust subsets)

Usage: aremc --check [--source-root DIR] SOURCE.arem
       aremc --check-rust [--source-root DIR] SOURCE.arem
       aremc --emit-rust [--no-std] [--source-root DIR] [-o FILE] SOURCE.arem
       aremc --emit-rust-bin [--source-root DIR] [-o FILE] SOURCE.arem

Options:
      --check            Check reachable modules and print entry binding types
      --check-rust       Run rustc on generated standalone Rust and report Arem locations
      --emit-rust        Check and emit a native Rust library to stdout
      --emit-rust-bin    Check and emit a native typed IO executable as Rust
      --no-std           Emit a no_std library; live String code uses alloc
  -o, --output FILE      Write emitted Rust to a new file (never overwrite)
      --source-root DIR  Import root (default: entry file's directory)
      --bundled MODULE   Select a bundled module instead of a source file
  -h, --help             Print help
  -V, --version          Print version

The Rust library backend supports unconstrained generic first-order functions,
records/enums, OCaml-style products (A * B), matching, regular recursive data,
and source imports. Nonopaque
records provide Rust new(...) constructors; only pub fields are public. Recursive
layout edges use Box. Higher-order exports, trait-constrained library contracts,
and callable/borrowed field layouts remain unsupported. The checker supports a
broader subset.
Core, Alloc, Std, and Test sources are bundled. Core uses Rust core only; Alloc
may use Rust alloc, and Std.IO provides hosted output/errors.
Core.Prelude is opened by default;
a leading unopen Core.Prelude opts out. Module APIs require pub declarations.
No code is executed by the compiler. Executable emission supports deferred,
consuming source-defined IO, Monad.bind let* sugar, explicit Rust foreign
declarations, native Result values, and explicit lifetimes on borrowed records.
Hosted programs can use Std.Async for Tokio tasks and Std.Concurrent for MVars
and OS threads.
Blanket Rust imports are not implemented in executable emission.
Numeric primitives are U64/U32/U16/U8, I64/I32/I16/I8, F64/F32 (no Int alias).
Suffixes such as 1u64 and 1.0f64 select a type; contextual literals default to I32/F64.
Library modules do not need a main binding; executables require IO<Unit> main.";

fn main() -> ExitCode {
    match run(env::args_os().skip(1)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("aremc: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run(arguments: impl Iterator<Item = OsString>) -> Result<(), String> {
    let mut path = None;
    let mut check = false;
    let mut check_rust = false;
    let mut emit = false;
    let mut emit_bin = false;
    let mut output = None;
    let mut positional_only = false;
    let mut source_root = None;
    let mut no_std = false;
    let mut bundled = None;
    let mut arguments = arguments;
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
                println!("aremc {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            if argument == "--check" {
                check = true;
                continue;
            }
            if argument == "--check-rust" {
                check_rust = true;
                continue;
            }
            if argument == "--emit-rust" {
                emit = true;
                continue;
            }
            if argument == "--emit-rust-bin" {
                emit_bin = true;
                continue;
            }
            if argument == "--no-std" {
                no_std = true;
                continue;
            }
            if argument == "-o" || argument == "--output" {
                let value = arguments.next().ok_or("expected a file after --output")?;
                if value.to_string_lossy().starts_with('-') {
                    return Err(
                        "expected a file after --output (use ./ for names starting with '-')"
                            .into(),
                    );
                }
                output = Some(PathBuf::from(value));
                continue;
            }
            if argument == "--source-root" {
                let value = arguments
                    .next()
                    .ok_or("expected a directory after --source-root")?;
                if value.to_string_lossy().starts_with('-') {
                    return Err("expected a directory after --source-root (use ./ for names starting with '-')".into());
                }
                source_root = Some(PathBuf::from(value));
                continue;
            }
            if argument == "--bundled" {
                let name = arguments
                    .next()
                    .ok_or("expected a module after --bundled")?;
                let name = name.to_str().ok_or("bundled module names must be UTF-8")?;
                if name.is_empty() || name.starts_with('-') || bundled.is_some() {
                    return Err("expected exactly one bundled module after --bundled".into());
                }
                bundled = Some(name.split('.').map(str::to_owned).collect::<Vec<_>>());
                continue;
            }
            if argument.to_string_lossy().starts_with('-') {
                return Err(format!(
                    "unknown option {}; use --help for usage",
                    argument.to_string_lossy()
                ));
            }
        }
        if path.replace(PathBuf::from(argument)).is_some() {
            return Err("expected exactly one source file".into());
        }
    }
    if [check, check_rust, emit, emit_bin]
        .into_iter()
        .filter(|mode| *mode)
        .count()
        != 1
    {
        return Err(
            "select exactly one mode: --check, --check-rust, --emit-rust or --emit-rust-bin".into(),
        );
    }
    if (check || check_rust) && output.is_some() {
        return Err("--output requires --emit-rust or --emit-rust-bin".into());
    }
    if no_std && !emit {
        return Err("--no-std requires --emit-rust (library emission)".into());
    }
    let checked = if let Some(name) = bundled {
        if path.is_some() || source_root.is_some() {
            return Err("--bundled cannot be combined with a source file or --source-root".into());
        }
        aremc::project::check_bundled(&name)
    } else {
        let path = path.ok_or("missing source file; use --help for usage")?;
        if path.extension().is_none_or(|extension| extension != "arem") {
            return Err("source file must have an .arem extension".into());
        }
        aremc::project::check_file(&path, source_root.as_deref())
    }
    .map_err(|error| error.to_string())?;
    if check_rust {
        return check_generated_rust(&checked);
    } else if check {
        for binding in &checked.entry().bindings {
            println!("{binding}");
        }
    } else {
        let rust = if emit_bin {
            aremc::executable::emit_rust_bin(&checked)
        } else if no_std {
            aremc::codegen::emit_rust_no_std(&checked)
        } else {
            aremc::codegen::emit_rust(&checked)
        }
        .map_err(|error| error.to_string())?;
        if let Some(output) = output {
            // Finish checking and lowering before creating output. create_new
            // also protects source files, symlinks, and earlier generated work.
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&output)
                .map_err(|error| {
                    format!(
                        "cannot create {} (output must not already exist): {error}",
                        output.display()
                    )
                })?;
            file.write_all(rust.as_bytes())
                .map_err(|error| format!("cannot write {}: {error}", output.display()))?;
        } else {
            std::io::stdout()
                .lock()
                .write_all(rust.as_bytes())
                .map_err(|error| format!("cannot write Rust output: {error}"))?;
        }
    }
    Ok(())
}

fn check_generated_rust(checked: &CheckedProject) -> Result<(), String> {
    let rust =
        aremc::executable::emit_mapped_rust_check(checked).map_err(|error| error.to_string())?;
    let scratch = tempfile::tempdir()
        .map_err(|error| format!("cannot create Rust check directory: {error}"))?;
    let path = scratch.path().join("arem_check.rs");
    std::fs::write(&path, &rust.code)
        .map_err(|error| format!("cannot write generated Rust: {error}"))?;
    let output = run_rustc(&path).map_err(|error| format!("cannot run rustc: {error}"))?;
    if output.status.success() {
        return Ok(());
    }
    let mut messages = Vec::new();
    for line in output.stderr.split(|byte| *byte == b'\n') {
        let Ok(value) = serde_json::from_slice(line) else {
            continue;
        };
        let Some(error) = RustDiagnostic::from_json(value, Some(&path)) else {
            continue;
        };
        if error.level != "error"
            || (!error.has_spans()
                && error.code.is_none()
                && error.message.starts_with("aborting due to"))
        {
            continue;
        }
        let mut locations = error.locations(&rust);
        if let Some(primary) = locations.next() {
            let code = error
                .code
                .as_ref()
                .map_or(String::new(), |code| format!("[{}]", code.code));
            let source = &checked.project.modules[primary.path].source;
            messages.push(
                Diagnostic {
                    span: primary.span,
                    message: error.message.clone(),
                }
                .render_with_level(primary.path, source, &format!("error{code}")),
            );
            let mut seen = Vec::new();
            for location in locations {
                if let Some(label) = location.label
                    && !seen.contains(&location)
                {
                    let source = &checked.project.modules[location.path].source;
                    messages.push(
                        Diagnostic {
                            span: location.span,
                            message: label.to_owned(),
                        }
                        .render_with_level(location.path, source, "note"),
                    );
                    seen.push(location);
                }
            }
        } else {
            messages.push(
                error
                    .rendered
                    .as_deref()
                    .unwrap_or(&error.message)
                    .trim_end()
                    .to_owned(),
            );
        }
    }
    if messages.is_empty() {
        return Err(format!(
            "Rust check failed ({}): {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Err(messages.join("\n"))
}
