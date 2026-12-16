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

#[test]
fn core_functions_compile_and_run_as_native_rust_without_external_dependencies() {
    let mut fixture = Fixture::new(&[(
        "Main.arem",
        "open Core.Bool\nopen Core.Cmp\nopen Core.Num\nlet not_value value = Core.Bool.not value\nlet both a b = and_ a b\nlet either a b = or_ a b\nlet smaller a b = min a b\nlet larger a b = max a b\nlet magnitude value = abs value\nlet sign value = signum value",
    )]);
    succeeds(fixture.run("assert!(!generated::not_value(true)); assert!(generated::not_value(false)); assert!(!generated::both(true, false)); assert!(generated::both(true, true)); assert!(generated::either(false, true)); assert!(!generated::either(false, false)); assert_eq!(generated::smaller(i64::MIN, i64::MAX), i64::MIN); assert_eq!(generated::larger(i64::MIN, i64::MAX), i64::MAX); assert_eq!(generated::magnitude(-42), 42); assert_eq!(generated::magnitude(0), 0); assert_eq!(generated::sign(i64::MIN), -1); assert_eq!(generated::sign(0), 0); assert_eq!(generated::sign(i64::MAX), 1); assert!(std::panic::catch_unwind(|| generated::magnitude(i64::MIN)).is_err());", true));
}

#[test]
fn core_prelude_example_emits_and_executes() {
    let mut fixture = Fixture::new(&[("Main.arem", include_str!("../../../examples/Core.arem"))]);
    succeeds(fixture.run("assert_eq!(generated::magnitude(-42), 42); assert_eq!(generated::at_least_zero(-10), 0); assert_eq!(generated::at_least_zero(10), 10); assert!(generated::is_nonzero(7)); assert!(!generated::is_nonzero(0));", false));
}

#[test]
fn standard_boolean_functions_keep_strict_argument_evaluation() {
    let mut fixture = Fixture::new(&[(
        "Main.arem",
        "open Core.Bool\nlet strict_and value = and_ false (1 / value = 0)\nlet strict_or value = or_ true (1 / value = 0)\nlet short_and value = false && (1 / value = 0)",
    )]);
    succeeds(fixture.run("assert!(std::panic::catch_unwind(|| generated::strict_and(0)).is_err()); assert!(std::panic::catch_unwind(|| generated::strict_or(0)).is_err()); assert!(!generated::short_and(0));", false));
}

#[test]
fn tree_shaking_omits_dead_imported_functions_and_entire_dead_modules() {
    let mut fixture = Fixture::new(&[
        (
            "Main.arem",
            "open Used\nopen Unused\nlet run x = Used.increment x",
        ),
        ("Used.arem", "let increment x = x + 1\nlet dead x = x / 0"),
        ("Unused.arem", "let polymorphic x = x"),
    ]);
    let rust = fixture.emit().unwrap();
    assert_eq!(rust.matches("pub fn ").count(), 2);
    assert!(!rust.contains("__arem_module_1"));
    assert!(!rust.contains("checked_div"));
    succeeds(fixture.run("assert_eq!(generated::run(41), 42);", false));
}

#[test]
fn core_prelude_emits_only_the_used_wrapper_and_its_implementation() {
    let mut fixture = Fixture::new(&[("Main.arem", "open Core.Prelude\nlet bounded x = min x 10")]);
    let rust = fixture.emit().unwrap();
    assert_eq!(rust.matches("pub fn ").count(), 3); // entry -> prelude min -> comparison min
    assert_eq!(rust.matches("mod __arem_module_").count(), 3);
    assert!(!rust.contains("checked_neg"));
    succeeds(fixture.run(
        "assert_eq!(generated::bounded(100), 10); assert_eq!(generated::bounded(3), 3);",
        true,
    ));
}

#[test]
fn every_public_entry_export_is_a_tree_shaking_root() {
    let fixture = Fixture::new(&[("Main.arem", "let first x = x + 1\nlet second x = x - 1")]);
    let rust = fixture.emit().unwrap();
    assert_eq!(rust.matches("pub fn ").count(), 2);
    assert!(rust.contains("as r#first;"));
    assert!(rust.contains("as r#second;"));
}

#[test]
fn shadowed_unreferenced_definitions_are_not_export_roots() {
    let mut fixture = Fixture::new(&[("Main.arem", "let value x = x\nlet value x = x + 2")]);
    let rust = fixture.emit().unwrap();
    assert_eq!(rust.matches("pub fn ").count(), 1);
    assert!(!rust.contains("__arem_binding_0"));
    succeeds(fixture.run("assert_eq!(generated::value(0), 2);", false));
}

#[test]
fn reachable_recursion_is_emitted_once_and_dead_recursion_is_omitted() {
    let mut fixture = Fixture::new(&[
        ("Main.arem", "open Helpers\nlet run x = count x"),
        (
            "Helpers.arem",
            "let rec count x = if x = 0 then 0 else count (x - 1)\nlet rec dead x = dead x",
        ),
    ]);
    assert_eq!(fixture.emit().unwrap().matches("pub fn ").count(), 2);
    succeeds(fixture.run("assert_eq!(generated::run(10), 0);", false));
}

#[test]
fn calls_in_unused_local_initializers_are_still_live_and_strict() {
    let mut fixture = Fixture::new(&[
        (
            "Main.arem",
            "open Helpers\nlet run x = let ignored = explode x in 42",
        ),
        (
            "Helpers.arem",
            "let explode x = 1 / x\nlet unrelated x = x + 1",
        ),
    ]);
    let rust = fixture.emit().unwrap();
    assert_eq!(rust.matches("pub fn ").count(), 2);
    assert!(rust.contains("checked_div"));
    succeeds(fixture.run("assert_eq!(generated::run(1), 42); assert!(std::panic::catch_unwind(|| generated::run(0)).is_err());", false));
}

#[test]
fn tree_shaking_never_hides_frontend_errors_in_unused_imports() {
    let fixture = Fixture::new(&[
        ("Main.arem", "open Broken\nlet run x = x + 1"),
        ("Broken.arem", "let unused x = x + true"),
    ]);
    let error = fixture.emit().unwrap_err();
    assert!(error.path.ends_with("Broken.arem"));
    assert!(error.diagnostic.message.contains("type mismatch"));
}

#[test]
fn unsupported_top_level_initializers_are_not_silently_discarded() {
    let fixture = Fixture::new(&[
        ("Main.arem", "open Helpers\nlet run x = x + 1"),
        ("Helpers.arem", "let unused = 1 / 0"),
    ]);
    let error = fixture.emit().unwrap_err();
    assert!(error.path.ends_with("Helpers.arem"));
    assert!(error.diagnostic.message.contains("top-level values"));
}

#[test]
fn conditional_call_edges_are_conservative_not_constant_folded() {
    let mut fixture = Fixture::new(&[
        (
            "Main.arem",
            "open Helpers\nlet run x = if true then live x else other x",
        ),
        ("Helpers.arem", "let live x = x + 1\nlet other x = x * 2"),
    ]);
    let rust = fixture.emit().unwrap();
    assert_eq!(rust.matches("pub fn ").count(), 3);
    assert!(rust.contains("checked_mul"));
    succeeds(fixture.run("assert_eq!(generated::run(1), 2);", false));
}

#[test]
fn shared_callees_are_emitted_once_across_multiple_export_roots() {
    let mut fixture = Fixture::new(&[
        (
            "Main.arem",
            "open Shared\nlet first x = increment x\nlet second x = increment x",
        ),
        ("Shared.arem", "let increment x = x + 1"),
    ]);
    let rust = fixture.emit().unwrap();
    assert_eq!(rust.matches("pub fn ").count(), 3);
    assert_eq!(rust.matches("checked_add").count(), 1);
    succeeds(fixture.run(
        "assert_eq!(generated::first(41), 42); assert_eq!(generated::second(0), 1);",
        false,
    ));
}

#[test]
fn parameter_shadowing_does_not_keep_an_unrelated_imported_function() {
    let mut fixture = Fixture::new(&[
        (
            "Main.arem",
            "open Shared\nlet run (increment : Int) = increment + 1",
        ),
        ("Shared.arem", "let increment x = x + 10"),
    ]);
    assert_eq!(fixture.emit().unwrap().matches("pub fn ").count(), 1);
    succeeds(fixture.run("assert_eq!(generated::run(41), 42);", false));
}
