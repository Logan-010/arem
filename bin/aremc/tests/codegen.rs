use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

use aremc::codegen::emit_rust;
use aremc::project::{ProjectError, check_file};

static NEXT_DIRECTORY: AtomicU64 = AtomicU64::new(0);

struct Fixture {
    root: PathBuf,
    files: BTreeSet<PathBuf>,
    directories: BTreeSet<PathBuf>,
}

impl Fixture {
    fn new(files: &[(&str, &str)]) -> Self {
        let parent =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/aremc-codegen-tests");
        fs::create_dir_all(&parent).unwrap();
        let root = parent.join(format!(
            "{}-{}",
            std::process::id(),
            NEXT_DIRECTORY.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let mut fixture = Self {
            root,
            files: BTreeSet::new(),
            directories: BTreeSet::new(),
        };
        for (name, source) in files {
            fixture.write(name, source);
        }
        fixture
    }

    fn write(&mut self, name: &str, contents: &str) {
        let path = self.root.join(name);
        let mut parent = path.parent().unwrap();
        while parent != self.root {
            self.directories.insert(parent.into());
            parent = parent.parent().unwrap();
        }
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, contents).unwrap();
        self.files.insert(path);
    }

    fn emit(&self) -> Result<String, ProjectError> {
        emit_rust(&check_file(&self.root.join("Main.arem"), None)?)
    }

    fn rustc(&mut self, source: &str, extra: &[&str], output: &str) {
        self.files.insert(self.root.join(output));
        let result = Command::new("rustc")
            .current_dir(&self.root)
            .args(["--edition=2024", "-Dwarnings", "-C", "overflow-checks=off"])
            .args(extra)
            .args([source, "-o", output])
            .output()
            .expect("rustc must be available for backend integration tests");
        assert!(
            result.status.success(),
            "generated Rust failed to compile:\n{}\n{}",
            String::from_utf8_lossy(&result.stderr),
            self.emit().unwrap()
        );
    }

    fn run(&mut self, assertions: &str, external_library: bool) -> Output {
        self.write("generated.rs", &self.emit().unwrap());
        let harness = if external_library {
            self.rustc(
                "generated.rs",
                &["--crate-type=rlib", "--crate-name=arem_sample"],
                "libarem_sample.rlib",
            );
            format!("use arem_sample as generated;\nfn main() {{ {assertions} }}\n")
        } else {
            format!(
                "mod generated {{ include!(\"generated.rs\"); }}\nfn main() {{ {assertions} }}\n"
            )
        };
        self.write("harness.rs", &harness);
        let extra = if external_library {
            vec!["--extern", "arem_sample=libarem_sample.rlib"]
        } else {
            vec![]
        };
        self.rustc("harness.rs", &extra, "program");
        Command::new(self.root.join("program")).output().unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        for path in &self.files {
            let _ = fs::remove_file(path);
        }
        let mut directories: Vec<_> = self.directories.iter().collect();
        directories.sort_by_key(|path| std::cmp::Reverse(path.components().count()));
        for path in directories {
            let _ = fs::remove_dir(path);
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
fn generated_native_library_can_be_called_from_a_separate_rust_crate() {
    let mut fixture = Fixture::new(&[("Main.arem", include_str!("../../../examples/Math.arem"))]);
    succeeds(fixture.run(
        "assert_eq!(generated::add(20, 22), 42); assert_eq!(generated::square(7), 49);",
        true,
    ));
}

#[test]
fn documented_rust_consumer_compiles_and_prints_the_expected_answer() {
    let mut fixture = Fixture::new(&[("Main.arem", include_str!("../../../examples/Math.arem"))]);
    fixture.write("generated.rs", &fixture.emit().unwrap());
    fixture.rustc(
        "generated.rs",
        &["--crate-type=rlib", "--crate-name=arem_math"],
        "libarem_math.rlib",
    );
    fixture.write(
        "consumer.rs",
        include_str!("../../../examples/rust_consumer.rs"),
    );
    fixture.rustc(
        "consumer.rs",
        &["--extern", "arem_math=libarem_math.rlib"],
        "program",
    );
    let output = Command::new(fixture.root.join("program")).output().unwrap();
    assert!(output.status.success());
    assert_eq!(output.stdout, b"42\n");
}

#[test]
fn recursion_conditionals_arithmetic_and_local_scopes_execute_correctly() {
    let mut fixture = Fixture::new(&[(
        "Main.arem",
        "let rec factorial n = if n = 0 then 1 else n * factorial (n - 1)\nlet adjust x = let x = x + 1 in let x = x * 2 in +x\nlet quotient x y = x / y\nlet neq x y = x <> y",
    )]);
    succeeds(fixture.run("assert_eq!(generated::factorial(6), 720); assert_eq!(generated::adjust(4), 10); assert_eq!(generated::quotient(9, 2), 4); assert!(generated::neq(1, 2));", false));
}

#[test]
fn strings_characters_unit_and_repeated_values_use_native_rust_types() {
    let mut fixture = Fixture::new(&[(
        "Main.arem",
        r#"
let choose flag (a : String) (b : String) = if flag then a else b
let reuse (text : String) = let a = choose true text text in choose false a text
let text (_ : Unit) = "quote: \"\nslash: \\ λ"
let character (_ : Unit) = 'λ'
let unit (_ : Unit) = ()
"#,
    )]);
    succeeds(fixture.run(r#"assert_eq!(generated::reuse(String::from("hello")), "hello"); assert_eq!(generated::text(()), "quote: \"\nslash: \\ λ"); assert_eq!(generated::character(()), 'λ'); let _: () = generated::unit(());"#, false));
}

#[test]
fn source_imports_lower_to_rust_modules_and_fully_applied_native_calls() {
    let mut fixture = Fixture::new(&[
        (
            "Main.arem",
            "open Math.Arithmetic\nlet calculate x = Math.Arithmetic.square (add x 1)",
        ),
        (
            "Math/Arithmetic.arem",
            "let add x y = x + y\nlet square x = x * x",
        ),
    ]);
    succeeds(fixture.run("assert_eq!(generated::calculate(6), 49);", false));
}

#[test]
fn opened_names_shadow_without_changing_earlier_calls_or_qualified_names() {
    let mut fixture = Fixture::new(&[
        (
            "Main.arem",
            "open First\nlet before x = step x\nopen Second\nlet after x = step x\nlet qualified x = First.step x",
        ),
        ("First.arem", "let step x = x + 1"),
        ("Second.arem", "let step x = x + 2"),
    ]);
    succeeds(fixture.run("assert_eq!(generated::before(0), 1); assert_eq!(generated::after(0), 2); assert_eq!(generated::qualified(0), 1);", false));
}

#[test]
fn function_and_parameter_shadowing_preserves_lexical_resolution() {
    let mut fixture = Fixture::new(&[(
        "Main.arem",
        "let value x = x + 1\nlet prior x = value x\nlet value x = x + 2\nlet current x = value x\nlet local (value : Int) = value + 3\nlet apostrophe (x' : Int) = let y' = x' + 1 in y'",
    )]);
    succeeds(fixture.run("assert_eq!(generated::prior(0), 1); assert_eq!(generated::value(0), 2); assert_eq!(generated::current(0), 2); assert_eq!(generated::local(0), 3); assert_eq!(generated::apostrophe(0), 1);", false));
}

#[test]
fn rust_keywords_in_exported_names_are_raw_identifiers() {
    let mut fixture = Fixture::new(&[("Main.arem", "let loop x = x + 1")]);
    succeeds(fixture.run("assert_eq!(generated::r#loop(1), 2);", false));
}

#[test]
fn boolean_operators_short_circuit_and_conditionals_do_not_evaluate_other_branches() {
    let mut fixture = Fixture::new(&[(
        "Main.arem",
        "let and_safe x = false && (1 / x = 0)\nlet or_safe x = true || (1 / x = 0)\nlet branch x = if true then x else 1 / 0",
    )]);
    succeeds(fixture.run("assert!(!generated::and_safe(0)); assert!(generated::or_safe(0)); assert_eq!(generated::branch(5), 5);", false));
}

#[test]
fn integer_failures_are_checked_even_with_rust_overflow_checks_disabled() {
    let mut fixture = Fixture::new(&[(
        "Main.arem",
        "let increment x = x + 1\nlet divide x y = x / y\nlet negate x = -x\nlet subtract x y = x - y\nlet multiply x y = x * y\nlet strict x = let unused = 1 / x in 42",
    )]);
    succeeds(fixture.run("assert!(std::panic::catch_unwind(|| generated::increment(i64::MAX)).is_err()); assert!(std::panic::catch_unwind(|| generated::divide(1, 0)).is_err()); assert!(std::panic::catch_unwind(|| generated::divide(i64::MIN, -1)).is_err()); assert!(std::panic::catch_unwind(|| generated::negate(i64::MIN)).is_err()); assert!(std::panic::catch_unwind(|| generated::subtract(i64::MIN, 1)).is_err()); assert!(std::panic::catch_unwind(|| generated::multiply(i64::MAX, 2)).is_err()); assert!(std::panic::catch_unwind(|| generated::strict(0)).is_err());", false));
}

#[test]
fn unsupported_checked_features_get_backend_diagnostics() {
    for (source, message) in [
        ("let id x = x", "polymorphic functions"),
        (
            "let apply (f : Int -> Int) x = f x",
            "higher-order function types",
        ),
        ("let answer = 42", "top-level values"),
        (
            "let add x y = x + y\nlet partial x = let f = add x in f 1",
            "partial",
        ),
        (
            "let f x = let local y = y + 1 in local x",
            "local function bindings",
        ),
        (
            "let f x = let local = fun y -> y + 1 in local x",
            "anonymous functions",
        ),
        (
            "let add x y = x + y\nlet f x = let alias = add in alias x 1",
            "first-class function values",
        ),
        (
            "let a x = x + 1\nlet f x = (if true then a else a) x",
            "only named",
        ),
        (
            "let rec action (x : Unit) : IO<Unit> = action x",
            "type `IO<Unit>`",
        ),
        (
            "let main : IO<Unit> = let rec loop x = loop x in loop ()",
            "IO entry points",
        ),
    ] {
        let fixture = Fixture::new(&[("Main.arem", source)]);
        let error = fixture.emit().unwrap_err();
        assert!(
            error.diagnostic.message.contains(message),
            "{source}\n{error}"
        );
        assert!(error.path.ends_with("Main.arem"));
    }
}

#[test]
fn invalid_rust_export_names_are_diagnosed_not_silently_renamed() {
    for name in ["self", "crate", "super", "foo'"] {
        let fixture = Fixture::new(&[("Main.arem", &format!("let {name} (x : Int) = x"))]);
        assert!(
            fixture
                .emit()
                .unwrap_err()
                .diagnostic
                .message
                .contains("cannot export")
        );
    }
}

#[test]
fn dependency_backend_errors_keep_the_original_source_location() {
    let fixture = Fixture::new(&[
        ("Main.arem", "open Shared\nlet use x = Shared.id (x + 1)"),
        ("Shared.arem", "let id x = x"),
    ]);
    let error = fixture.emit().unwrap_err();
    assert!(error.path.ends_with("Shared.arem"));
    assert!(error.diagnostic.message.contains("polymorphic"));
}

#[test]
fn output_is_deterministic_and_independent_of_absolute_source_paths() {
    let files = [
        ("Main.arem", "open Shared\nlet use x = add x 1"),
        ("Shared.arem", "let add x y = x + y"),
    ];
    let first = Fixture::new(&files);
    let second = Fixture::new(&files);
    assert_eq!(first.emit().unwrap(), second.emit().unwrap());
    assert_eq!(first.emit().unwrap(), first.emit().unwrap());
}
