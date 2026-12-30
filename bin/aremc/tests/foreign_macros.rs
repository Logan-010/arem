use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

struct Fixture {
    root: PathBuf,
}
impl Fixture {
    fn new(source: &str) -> Self {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/aremc-foreign-macro-tests")
            .join(format!(
                "{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        fs::create_dir_all(&root).unwrap();
        let fixture = Self { root };
        fixture.write("Main.arem", source);
        fixture
    }
    fn write(&self, name: &str, source: &str) {
        fs::write(self.root.join(name), source).unwrap();
    }
    fn emit(&self, no_std: bool) -> String {
        let checked = aremc::project::check_file(&self.root.join("Main.arem"), None).unwrap();
        if no_std {
            aremc::codegen::emit_rust_no_std(&checked)
        } else {
            aremc::codegen::emit_rust(&checked)
        }
        .unwrap()
    }
    fn rustc(&self, source: &str, args: &[&str], output: &str) -> Output {
        Command::new("rustc")
            .current_dir(&self.root)
            .args(["--edition=2024", "-Dwarnings", source])
            .args(args)
            .args(["-o", output])
            .output()
            .unwrap()
    }
    fn run(&self, no_std: bool, consumer: &str) {
        let rust = self.emit(no_std);
        assert_eq!(rust, self.emit(no_std));
        self.write("generated.rs", &rust);
        succeeds(self.rustc(
            "generated.rs",
            &["--crate-type=rlib", "--crate-name=macros"],
            "libmacros.rlib",
        ));
        self.write("consumer.rs", consumer);
        succeeds(self.rustc(
            "consumer.rs",
            &["--extern", "macros=libmacros.rlib"],
            "consumer",
        ));
        succeeds(Command::new(self.root.join("consumer")).output().unwrap());
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        for entry in fs::read_dir(&self.root).unwrap() {
            let _ = fs::remove_file(entry.unwrap().path());
        }
        let _ = fs::remove_dir(&self.root);
    }
}
fn succeeds(output: Output) {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn arem_tests_run_in_each_module_in_hosted_and_portable_rust_harnesses() {
    let fixture = Fixture::new("open Unrelated\nopen Checks");
    fixture.write(
        "Checks.arem",
        "open Helper\n\
         open Core.IO\n\
         foreign pure macro eq = rust \"core::assert_eq\"\n\
         let expected = 42\n\
         test arithmetic = (eq (answer ()) expected : Unit)\n\
         test effect = let* n = pure (answer ()) in pure (eq n expected : Unit)\n\
         test failing = let* n = pure (answer ()) in pure (eq n 0 : Unit)\n\
         let expected = 0",
    );
    fixture.write(
        "Unrelated.arem",
        "foreign pure macro eq = rust \"core::assert_eq\"\n\
         let poison = (eq 0 1 : Unit)",
    );
    fixture.write(
        "Helper.arem",
        "foreign macro eq = rust \"core::assert_eq\"\n\
         let base = 40\n\
         pub let answer (_ : Unit) = base + 2\n\
         test arithmetic = (eq (answer ()) 42 : Unit)",
    );
    for no_std in [false, true] {
        let rust = fixture.emit(no_std);
        assert_eq!(rust.matches("mod tests {").count(), 2);
        fixture.write("generated.rs", &rust);
        succeeds(fixture.rustc("generated.rs", &["--test"], "suite"));
        let run = |args: &[&str]| {
            Command::new(fixture.root.join("suite"))
                .args(args)
                .output()
                .unwrap()
        };
        let output = run(&["--skip", "::failing"]);
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert_eq!(
            stdout.matches("::tests::arithmetic ... ok").count(),
            2,
            "{stdout}"
        );
        assert!(stdout.contains("::tests::effect ... ok"), "{stdout}");
        succeeds(output);

        let output = run(&["failing"]);
        assert!(!output.status.success(), "{output:?}");
        assert!(String::from_utf8_lossy(&output.stdout).contains("::tests::failing ... FAILED"));
    }
}

#[test]
fn executable_emission_gates_test_rust_and_never_runs_tests_from_main() {
    let fixture = Fixture::new(
        "open Core.IO\n\
         foreign pure macro only_in_tests = rust \"core::missing_test_macro\"\n\
         test exercise = (only_in_tests : Unit)\n\
         let main = pure ()",
    );
    let checked = aremc::project::check_file(&fixture.root.join("Main.arem"), None).unwrap();
    let rust = aremc::executable::emit_rust_bin(&checked).unwrap();
    assert!(rust.contains("#[test]\nfn r#exercise()"));
    fixture.write("generated.rs", &rust);
    succeeds(fixture.rustc("generated.rs", &[], "program"));
    succeeds(Command::new(fixture.root.join("program")).output().unwrap());
    let error = fixture.rustc("generated.rs", &["--test"], "suite");
    assert!(!error.status.success(), "{error:?}");
    assert!(String::from_utf8_lossy(&error.stderr).contains("missing_test_macro"));
}

#[test]
fn macro_invocations_compile_into_strict_expansions() {
    let fixture = Fixture::new(
        "foreign pure macro assert_eq = rust \"core::assert_eq\"\n\
         let identity (value : Str) = value\n\
         pub let checked_hello = (assert_eq \"hello\" (identity \"hello\") : Unit)\n\
         pub let checked_world = (assert_eq \"world\" \"world\" : Unit)",
    );
    let rust = fixture.emit(false);
    assert!(rust.contains("let __macro_1 = "), "{rust}");
    assert!(
        rust.contains("core::assert_eq!(\"hello\", __macro_1)"),
        "{rust}"
    );
    assert!(
        rust.contains("core::assert_eq!(\"world\", \"world\")"),
        "{rust}"
    );
    for no_std in [false, true] {
        // Effectful bindings export as Instance methods in Rust libraries;
        // invoking them runs the strict macro expansion (panic on mismatch).
        fixture.run(
            no_std,
            "use macros::__arem_initialization::initialize;\nfn main() { let instance = initialize(); instance.checked_hello(); instance.checked_world(); }",
        );
    }
}

#[test]
fn generated_rust_libraries_pass_format_strings_as_literals() {
    for (no_std, path) in [(false, "std::format"), (true, "alloc::format")] {
        let fixture = Fixture::new(&format!(
            "foreign pure macro format = rust \"{path}\"\n\
             pub let render (value : I32) : String = (format \"answer: {{}}\" value : String)"
        ));
        let rust = fixture.emit(no_std);
        assert!(
            rust.contains(&format!("{path}!(\"answer: {{}}\", __macro_1)")),
            "{rust}"
        );
        fixture.run(
            no_std,
            "fn main() { assert_eq!(macros::render(42), \"answer: 42\"); }",
        );
    }
}

const UNSAFE_READ_MACRO: &str = r#"
#[macro_export]
macro_rules! read_number {
    () => { *(&42_i32 as *const i32) };
}
"#;

#[test]
fn explicit_unsafe_scope_covers_pure_macros_and_deferred_actions() {
    let source = r#"
open Core.IO (IO)
foreign pure macro instant = rust "crate::read_number"
foreign macro delayed = rust "crate::read_number"
pub let immediate (_ : Unit) = unsafe (instant : I32)
pub let pending (_ : Unit) : IO<I32> = unsafe (delayed : I32)
"#;
    let fixture = Fixture::new(source);
    for no_std in [false, true] {
        let rust = fixture.emit(no_std);
        fixture.write("generated.rs", &(rust + UNSAFE_READ_MACRO));
        succeeds(fixture.rustc(
            "generated.rs",
            &["--crate-type=rlib", "--crate-name=macros"],
            "libmacros.rlib",
        ));
        fixture.write(
            "consumer.rs",
            r#"
fn main() {
    assert_eq!(macros::immediate(()), 42);
    assert_eq!(macros::__arem_io::unsafe_perform_io(macros::pending(())), 42);
}
"#,
        );
        succeeds(fixture.rustc(
            "consumer.rs",
            &["--extern", "macros=libmacros.rlib"],
            "consumer",
        ));
        succeeds(
            Command::new(fixture.root.join("consumer"))
                .output()
                .unwrap(),
        );
    }
    fixture.write(
        "Main.arem",
        &(source.to_owned()
            + r#"
open Core.IO (pure)
foreign pure macro assert = rust "core::assert_eq"
let main =
  let read = unsafe (
    let rec read (count : I32) =
      if count = 0 then (instant : I32) else read (count - 1)
    in read 1) in
  let* value = pending () in
  pure (assert value read : Unit)
"#),
    );
    let checked = aremc::project::check_file(&fixture.root.join("Main.arem"), None).unwrap();
    let rust = aremc::executable::emit_rust_bin(&checked).unwrap();
    fixture.write("generated.rs", &(rust + UNSAFE_READ_MACRO));
    succeeds(fixture.rustc("generated.rs", &[], "program"));
    succeeds(Command::new(fixture.root.join("program")).output().unwrap());
}

#[test]
fn macro_imports_do_not_authorize_unsafe_operations() {
    let source = "open Core.IO (pure)\n\
                  foreign macro read_number = rust \"crate::read_number\"\n\
                  pub let unchecked (_ : Unit) = (read_number : I32)\n\
                  pub let caller (_ : Unit) = unsafe (unchecked ())";
    let fixture = Fixture::new(source);
    let rust = fixture.emit(false);
    fixture.write("generated.rs", &(rust + UNSAFE_READ_MACRO));
    let output = fixture.rustc("generated.rs", &["--crate-type=rlib"], "libmacros.rlib");
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("E0133"));

    fixture.write(
        "Main.arem",
        &format!("{source}\nlet main = let* _ = caller () in pure ()"),
    );
    let checked = aremc::project::check_file(&fixture.root.join("Main.arem"), None).unwrap();
    let rust = aremc::executable::emit_rust_bin(&checked).unwrap();
    fixture.write("generated.rs", &(rust + UNSAFE_READ_MACRO));
    let output = fixture.rustc("generated.rs", &[], "program");
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("E0133"));
}
