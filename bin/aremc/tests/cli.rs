use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
mod support;

static NEXT_DIRECTORY: AtomicU64 = AtomicU64::new(0);

#[test]
fn rust_check_reports_a_move_and_later_use_at_their_arem_locations() {
    let fixture = Fixture::new(
        "open Alloc.String (from)\n\
         let result =\n\
         \x20 let local = String.from \"💡\" in\n\
         \x20 let moved = local in\n\
         \x20 local\n",
    );
    assert!(
        fixture
            .command(&["--check", "Example.arem"])
            .status
            .success()
    );
    let output = fixture.command(&["--check-rust", "Example.arem"]);
    assert!(!output.status.success());
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(
        stderr.contains("Example.arem:5:3: error[E0382]"),
        "{stderr}"
    );
    assert!(stderr.contains("use of moved value: `local`"), "{stderr}");
    assert!(!stderr.contains("__value_"), "{stderr}");
    assert!(
        stderr.contains("Example.arem:4:15: note: value moved here"),
        "{stderr}"
    );

    let fixed = Fixture::new("open Alloc.String (from)\nlet result = String.from \"💡\"");
    let output = fixed.command(&["--check-rust", "Example.arem"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn rust_check_reports_a_specialized_body_in_its_defining_module() {
    let mut fixture = Fixture::new("open Shared\nlet result = Shared.twice ()");
    fixture.write(
        "Shared.arem",
        "open Alloc.String (from)\n\
         pub let twice (_ : Unit) =\n\
         \x20 let local = String.from \"💡\" in\n\
         \x20 let moved = local in\n\
         \x20 local\n",
    );
    let output = fixture.command(&["--check-rust", "Example.arem"]);
    assert!(!output.status.success());
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(stderr.contains("Shared.arem:5:3: error[E0382]"), "{stderr}");
    assert!(
        stderr.contains("Shared.arem:4:15: note: value moved here"),
        "{stderr}"
    );
}

#[test]
fn library_record_cli_emits_portable_types_and_refuses_to_overwrite() {
    let mut fixture = Fixture::new(include_str!("../../../examples/RecordLibrary.arem"));
    fixture.extra_files.push(fixture.root.join("generated.rs"));
    let args = [
        "--emit-rust",
        "--no-std",
        "Example.arem",
        "-o",
        "generated.rs",
    ];
    let output = fixture.command(&args);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stdout.is_empty());
    let rust = fs::read_to_string(fixture.root.join("generated.rs")).unwrap();
    assert!(rust.contains("#![no_std]"));
    assert!(rust.contains("as r#Point;"));
    assert!(!fixture.command(&args).status.success());
    assert_eq!(
        fs::read_to_string(fixture.root.join("generated.rs")).unwrap(),
        rust
    );
}

#[test]
fn unsupported_record_layouts_do_not_write_library_output() {
    for source in [
        "pub type Callback = { pub function: I32 -> I32 -> I32 }",
        "pub type Borrowed = { pub value: &String }",
    ] {
        let fixture = Fixture::new(source);
        let output = fixture.command(&["--emit-rust", "Example.arem", "-o", "generated.rs"]);
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
        assert!(!fixture.root.join("generated.rs").exists());
    }
}

#[test]
fn no_std_cli_validates_modes_and_protects_output_files() {
    let mut fixture = Fixture::new("pub let identity (value : I32) : I32 = value");
    for mode in ["--check", "--emit-rust-bin"] {
        let output = fixture.command(&[mode, "--no-std", "Example.arem", "-o", "generated.rs"]);
        assert!(!output.status.success());
        assert!(!fixture.root.join("generated.rs").exists());
    }
    let output = fixture.command(&[
        "--emit-rust",
        "--no-std",
        "Example.arem",
        "-o",
        "generated.rs",
    ]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    fixture.extra_files.push(fixture.root.join("generated.rs"));
    let original = fs::read_to_string(fixture.root.join("generated.rs")).unwrap();
    assert!(original.contains("#![no_std]"));
    let output = fixture.command(&[
        "--emit-rust",
        "--no-std",
        "Example.arem",
        "-o",
        "generated.rs",
    ]);
    assert!(!output.status.success());
    assert_eq!(
        fs::read_to_string(fixture.root.join("generated.rs")).unwrap(),
        original
    );
}

#[test]
fn no_std_cli_errors_do_not_create_output() {
    let fixture = Fixture::new("open Std.IO\npub let identity (value : I32) : I32 = value");
    let output = fixture.command(&[
        "--emit-rust",
        "--no-std",
        "Example.arem",
        "-o",
        "generated.rs",
    ]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("--no-std"));
    assert!(!fixture.root.join("generated.rs").exists());
    assert!(output.stdout.is_empty());
}

#[test]
fn library_cli_accepts_unused_io_declarations_without_emitting_io_runtime() {
    let mut fixture =
        Fixture::new("open Shared\npub let answer (value : I32) : I32 = Shared.answer value");
    fixture.write("Shared.arem", "open Core.IO\npub type Box = Box of I32\npub foreign unused : String -> IO<Unit> = rust \"__arem::write_line\"\npub let answer (value : I32) : I32 = value + 1");
    fixture.extra_files.push(fixture.root.join("generated.rs"));
    let output = fixture.command(&["--emit-rust", "Example.arem", "-o", "generated.rs"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let rust = fs::read_to_string(fixture.root.join("generated.rs")).unwrap();
    assert!(!rust.contains("__arem::"));
    assert!(!rust.contains("__AremType"));
    assert!(output.stdout.is_empty());
}

#[test]
fn reachable_foreign_library_errors_create_no_output_and_report_the_declaration() {
    let mut fixture = Fixture::new(
        "open Shared\npub let answer (value : I32) : I32 = let ignored = Shared.call value in value",
    );
    fixture.write(
        "Shared.arem",
        "open Core.IO\npub foreign call : I32 -> I32 -> IO<I32> = rust \"core::cmp::max\"",
    );
    let output = fixture.command(&["--emit-rust", "Example.arem", "-o", "generated.rs"]);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("Shared.arem:2:"), "{stderr}");
    assert!(stderr.contains("requires --emit-rust-bin"), "{stderr}");
    assert!(!fixture.root.join("generated.rs").exists());
    assert!(output.stdout.is_empty());
}

#[test]
fn unknown_trait_bounds_fail_before_creating_emitted_output() {
    let fixture = Fixture::new("pub let min<'a: Ord> (x : 'a) (y : 'a) : 'a = x");
    for mode in ["--check", "--emit-rust", "--emit-rust-bin"] {
        let mut args = vec![mode, "Example.arem"];
        if mode != "--check" {
            args.extend(["-o", "generated.rs"]);
        }
        let output = fixture.command(&args);
        assert!(!output.status.success(), "{mode}");
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(stderr.contains("unknown trait bound `Ord`"), "{stderr}");
        assert!(!fixture.root.join("generated.rs").exists());
    }
}

struct Fixture {
    root: PathBuf,
    extra_files: Vec<PathBuf>,
    directories: BTreeSet<PathBuf>,
}

impl Fixture {
    fn new(source: &str) -> Self {
        let parent = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/aremc-tests");
        fs::create_dir_all(&parent).unwrap();
        let root = parent.join(format!(
            "{}-{}",
            std::process::id(),
            NEXT_DIRECTORY.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        fs::write(
            root.join("Example.arem"),
            support::hosted_source(source).as_bytes(),
        )
        .unwrap();
        Self {
            root,
            extra_files: Vec::new(),
            directories: BTreeSet::new(),
        }
    }

    fn write(&mut self, relative: &str, source: &str) {
        let path = self.root.join(relative);
        let mut parent = path.parent().unwrap();
        while parent != self.root {
            self.directories.insert(parent.into());
            parent = parent.parent().unwrap();
        }
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, support::hosted_source(source).as_bytes()).unwrap();
        self.extra_files.push(path);
    }

    fn command(&self, arguments: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_aremc"))
            .current_dir(&self.root)
            .args(arguments)
            .output()
            .unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        for path in self.extra_files.iter().rev() {
            let _ = fs::remove_file(path);
        }
        let mut directories: Vec<_> = self.directories.iter().collect();
        directories.sort_by_key(|path| std::cmp::Reverse(path.components().count()));
        for directory in directories {
            let _ = fs::remove_dir(directory);
        }
        let _ = fs::remove_file(self.root.join("Example.arem"));
        let _ = fs::remove_dir(&self.root);
    }
}

#[test]
fn checks_the_example_and_prints_inferred_signatures() {
    let source = include_str!("../../../examples/Math.arem");
    let fixture = Fixture::new(source);
    let output = fixture.command(&["--check", "Example.arem"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "add : 'a -> 'b -> Core.Ops.Add.Output<'a, 'b> where 'a: Core.Ops.Add<'b>\nsquare : I32 -> I32\n"
    );
    assert_eq!(
        fs::read_to_string(fixture.root.join("Example.arem")).unwrap(),
        source
    );
    assert_eq!(fs::read_dir(&fixture.root).unwrap().count(), 1);
}

#[test]
fn polymorphic_signatures_are_deterministic() {
    let fixture = Fixture::new("let id x = x\nlet number = id 1\nlet boolean = id true");
    let output = fixture.command(&["--check", "Example.arem"]);
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "id : 'a -> 'a\nnumber : I32\nboolean : Bool\n"
    );
    assert_eq!(
        output.stdout,
        fixture.command(&["--check", "Example.arem"]).stdout
    );
}

#[test]
fn type_errors_include_source_locations_and_underlines() {
    let fixture = Fixture::new("-- Heading\nlet x = 1 + true");
    let output = fixture.command(&["--check", "Example.arem"]);
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("Example.arem:2:9: error: type mismatch"));
    assert!(stderr.contains("2 | let x = 1 + true"));
    assert!(stderr.contains("^^^^"));
}

#[test]
fn syntax_and_name_errors_fail_without_partial_signatures() {
    for source in ["let x =", "let ok = 1\nlet bad = missing"] {
        let fixture = Fixture::new(source);
        let output = fixture.command(&["--check", "Example.arem"]);
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
        assert!(String::from_utf8_lossy(&output.stderr).contains("error:"));
    }
}

#[test]
fn check_does_not_execute_recursion_or_io_actions() {
    let fixture =
        Fixture::new("open Core.IO\nlet rec loop x = loop x\nlet main : IO<Unit> = loop ()");
    let output = fixture.command(&["--check", "Example.arem"]);
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("main : IO<Unit>"));
}

#[test]
fn main_rust_imports_and_missing_modules_are_rejected() {
    for (source, message) in [
        ("let main = 1", "type mismatch"),
        ("open rust Rayon.Prelude", "Rust imports"),
        ("open Module", "cannot load module `Module`"),
    ] {
        let fixture = Fixture::new(source);
        let output = fixture.command(&["--check", "Example.arem"]);
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains(message));
    }
}

#[test]
fn help_and_version_succeed_without_check_or_source() {
    let fixture = Fixture::new("");
    let help = fixture.command(&["--help"]);
    assert!(help.status.success());
    assert!(String::from_utf8_lossy(&help.stdout).contains("Usage: aremc --check"));
    let version = fixture.command(&["--version"]);
    assert!(version.status.success());
    assert_eq!(
        String::from_utf8_lossy(&version.stdout).trim(),
        format!("aremc {}", env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn missing_arguments_unknown_options_and_read_errors_fail() {
    let fixture = Fixture::new("");
    for arguments in [
        vec![],
        vec!["Example.arem"],
        vec!["--unknown"],
        vec!["--check"],
        vec!["--check", "missing.arem"],
        vec!["--check", "wrong.txt"],
        vec!["--check", "Example.arem", "other.arem"],
        vec!["--check", "--source-root"],
        vec!["--check", "--source-root", "--help"],
        vec!["--check", "--source-root", "missing", "Example.arem"],
        vec!["--check", "--emit-rust", "Example.arem"],
        vec!["--emit-rust"],
        vec!["--emit-rust", "-o"],
        vec!["--emit-rust", "-o", "--help"],
        vec!["--check", "-o", "generated.rs", "Example.arem"],
    ] {
        let output = fixture.command(&arguments);
        assert!(!output.status.success(), "accepted {arguments:?}");
        assert!(!output.stderr.is_empty());
    }
}

#[test]
fn option_terminator_is_supported() {
    let fixture = Fixture::new("let x = 1");
    assert!(
        fixture
            .command(&["--check", "--", "Example.arem"])
            .status
            .success()
    );
}

#[test]
fn cli_checks_source_imports_and_prints_only_entry_bindings() {
    let mut fixture = Fixture::new("open Module.Sub\nlet answer = Module.Sub.increment 1");
    fixture.write("Module/Sub.arem", "pub let increment x = x + 1");
    let output = fixture.command(&["--check", "Example.arem"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout), "answer : I32\n");
}

#[test]
fn cli_accepts_an_explicit_source_root() {
    let mut fixture = Fixture::new("open Shared\nlet answer = value");
    fixture.write("lib/Shared.arem", "pub let value = 1");
    assert!(
        !fixture
            .command(&["--check", "Example.arem"])
            .status
            .success()
    );
    let output = fixture.command(&["--check", "--source-root", "lib", "Example.arem"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout), "answer : I32\n");
}

#[test]
fn imported_errors_and_cycles_fail_with_the_dependency_location() {
    let mut fixture = Fixture::new("open Broken");
    fixture.write("Broken.arem", "let broken = true + 1");
    let output = fixture.command(&["--check", "Example.arem"]);
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("Broken.arem:1:14: error: type mismatch")
    );
    fs::write(fixture.root.join("Broken.arem"), "open Example").unwrap();
    let output = fixture.command(&["--check", "Example.arem"]);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("Broken.arem:1:1:"));
    assert!(stderr.contains("cyclic module import"));
}

#[test]
fn emit_rust_stdout_contains_only_generated_code() {
    let fixture = Fixture::new(include_str!("../../../examples/Math.arem"));
    let output = fixture.command(&["--emit-rust", "Example.arem"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let rust = String::from_utf8(output.stdout).unwrap();
    assert!(rust.starts_with("// Generated by aremc."));
    assert!(rust.contains("as r#add;"));
    assert!(rust.contains("i32"));
    assert!(output.stderr.is_empty());
    assert_eq!(fs::read_dir(&fixture.root).unwrap().count(), 1);
}

#[test]
fn emission_writes_new_files_but_refuses_to_overwrite_existing_output() {
    let mut fixture = Fixture::new("pub let increment x = x + 1");
    let path = fixture.root.join("generated.rs");
    fixture.extra_files.push(path.clone());
    let arguments = ["--emit-rust", "Example.arem", "-o", "generated.rs"];
    let output = fixture.command(&arguments);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stdout.is_empty());
    let rust = fs::read_to_string(&path).unwrap();
    assert!(rust.contains("as r#increment;"));
    let output = fixture.command(&arguments);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("output must not already exist"));
    assert_eq!(fs::read_to_string(&path).unwrap(), rust);
}

#[test]
fn frontend_and_backend_errors_do_not_create_output_or_print_partial_rust() {
    for source in [
        "let bad (x : I32) = x + true",
        "pub let returned (function : I32 -> I32 -> I32 -> I32) = function",
    ] {
        let mut fixture = Fixture::new(source);
        fixture.extra_files.push(fixture.root.join("generated.rs"));
        let output = fixture.command(&["--emit-rust", "-o", "generated.rs", "Example.arem"]);
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
        assert!(!fixture.root.join("generated.rs").exists());
    }
}

#[test]
fn emission_cannot_overwrite_its_source() {
    let source = "let increment x = x + 1";
    let fixture = Fixture::new(source);
    let output = fixture.command(&["--emit-rust", "Example.arem", "--output", "Example.arem"]);
    assert!(!output.status.success());
    assert_eq!(
        fs::read_to_string(fixture.root.join("Example.arem")).unwrap(),
        source
    );
}

#[cfg(unix)]
#[test]
fn emission_refuses_existing_symlink_outputs() {
    let source = "let increment x = x + 1";
    let mut fixture = Fixture::new(source);
    let path = fixture.root.join("generated.rs");
    std::os::unix::fs::symlink("Example.arem", &path).unwrap();
    fixture.extra_files.push(path);
    let output = fixture.command(&["--emit-rust", "Example.arem", "-o", "generated.rs"]);
    assert!(!output.status.success());
    assert_eq!(
        fs::read_to_string(fixture.root.join("Example.arem")).unwrap(),
        source
    );
}

#[test]
fn core_prelude_checks_and_emits_without_any_local_core_files() {
    let fixture = Fixture::new(include_str!("../../../examples/Core.arem"));
    let output = fixture.command(&["--check", "Example.arem"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "magnitude : 'a -> 'a where 'a: Core.Num.Signed\nat_least_zero : I32 -> I32\nis_nonzero : I32 -> Bool\n"
    );
    let emitted = fixture.command(&["--emit-rust", "Example.arem"]);
    assert!(
        emitted.status.success(),
        "{}",
        String::from_utf8_lossy(&emitted.stderr)
    );
    assert!(String::from_utf8_lossy(&emitted.stdout).contains("as r#magnitude;"));
    assert_eq!(fs::read_dir(&fixture.root).unwrap().count(), 1);
}

#[test]
fn unknown_core_import_has_a_source_located_diagnostic() {
    let fixture = Fixture::new("open Core.Missing");
    let output = fixture.command(&["--check", "Example.arem"]);
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("Example.arem:1:1: error: unknown Core module `Core.Missing`")
    );
}

#[test]
fn relocated_compiler_binary_keeps_its_standard_library() {
    let mut fixture = Fixture::new("open Core.Cmp\nlet smaller x y = min x y");
    let compiler = fixture.root.join("relocated-aremc");
    // Relocate with a hard link rather than a copy: a copy would hold a
    // writable descriptor in this test process while another test thread's
    // child inherits it, and Linux refuses to exec a file that is open for
    // writing elsewhere (ETXTBSY, "Text file busy"). A hard link only adds a
    // second name, so no writable descriptor is ever created.
    fs::hard_link(env!("CARGO_BIN_EXE_aremc"), &compiler).unwrap();
    fixture.extra_files.push(compiler.clone());
    let output = Command::new(&compiler)
        .current_dir(&fixture.root)
        .args(["--check", "Example.arem"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "smaller : 'a -> 'a -> 'a where 'a: Core.Cmp.Ord.Ord\n"
    );
}
