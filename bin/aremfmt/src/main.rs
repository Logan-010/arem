use std::env;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "usage: aremfmt [--check | --diff | --write] [FILE ... | -]";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Print,
    Check,
    Diff,
    Write,
}

fn main() -> ExitCode {
    match run() {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("aremfmt: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<bool, Box<dyn std::error::Error>> {
    let mut mode = Mode::Print;
    let mut files = Vec::new();
    let mut positional = false;
    for arg in env::args_os().skip(1) {
        match arg.to_str().filter(|_| !positional) {
            Some("--") => positional = true,
            Some("-h" | "--help") => {
                println!("{USAGE}");
                return Ok(true);
            }
            Some("--check") if mode == Mode::Print => mode = Mode::Check,
            Some("--diff") if mode == Mode::Print => mode = Mode::Diff,
            Some("--write") if mode == Mode::Print => mode = Mode::Write,
            Some(flag) if flag.starts_with('-') && flag != "-" => return Err(USAGE.into()),
            _ => files.push(PathBuf::from(arg)),
        }
    }
    if files.is_empty() {
        files.push(PathBuf::from("-"));
    }
    if (mode == Mode::Print && files.len() != 1)
        || (files.len() > 1 || mode == Mode::Write)
            && files.iter().any(|file| file == Path::new("-"))
    {
        return Err(USAGE.into());
    }

    let mut unchanged = true;
    for path in files {
        let source = if path == Path::new("-") {
            let mut source = String::new();
            io::stdin().read_to_string(&mut source)?;
            source
        } else {
            fs::read_to_string(&path).map_err(|error| format!("{}: {error}", path.display()))?
        };
        let formatted = aremfmt::format(&source).map_err(|error| error.render(&path, &source))?;
        match mode {
            Mode::Print => io::stdout().lock().write_all(formatted.as_bytes())?,
            Mode::Check if formatted != source => {
                eprintln!("{}: formatting differs", path.display());
                unchanged = false;
            }
            Mode::Diff if formatted != source => {
                let label = path.to_string_lossy();
                let diff = similar::TextDiff::from_lines(&source, &formatted);
                write!(
                    io::stdout().lock(),
                    "{}",
                    diff.unified_diff().header(&label, &label)
                )?;
                unchanged = false;
            }
            Mode::Write if formatted != source => {
                replace(&path, &formatted)
                    .map_err(|error| format!("{}: {error}", path.display()))?;
            }
            _ => {}
        }
    }
    Ok(unchanged)
}

fn replace(path: &Path, formatted: &str) -> io::Result<()> {
    // Follow source symlinks without replacing the link itself.
    let path = fs::canonicalize(path)?;
    let parent = path.parent().expect("canonical file has a parent");
    let permissions = fs::metadata(&path)?.permissions();
    let mut output = tempfile::NamedTempFile::new_in(parent)?;
    output.write_all(formatted.as_bytes())?;
    output.as_file().set_permissions(permissions)?;
    output.persist(path)?;
    Ok(())
}
