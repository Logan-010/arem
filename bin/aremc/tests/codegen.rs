use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
mod support;

use aremc::codegen::emit_rust;
use aremc::project::{ProjectError, check_file};

static NEXT_DIRECTORY: AtomicU64 = AtomicU64::new(0);

#[test]
fn no_std_libraries_compile_and_link_from_separate_rust_consumers() {
    for (source, assertions, allocated) in [
        (
            "pub let magnitude (value : I32) : I32 = abs value",
            "assert_eq!(arem_sample::magnitude(-42), 42);",
            false,
        ),
        (
            "pub let text (_ : Unit) : String = \"portable\"\npub let identity (value : String) : String = value",
            "assert_eq!(arem_sample::identity(arem_sample::text(())), \"portable\");",
            true,
        ),
        (
            "unopen Core.Prelude\nlet dead (_ : Unit) : String = \"unused\"\npub let identity (value : I32) : I32 = value",
            "assert_eq!(arem_sample::identity(42), 42);",
            false,
        ),
        (
            "pub let identity (value : String) : String = value",
            "assert_eq!(arem_sample::identity(String::from(\"owned\")), \"owned\");",
            true,
        ),
    ] {
        let mut fixture = Fixture::new(&[("Main.arem", source)]);
        let checked = check_file(&fixture.root.join("Main.arem"), None).unwrap();
        let rust = aremc::codegen::emit_rust_no_std(&checked).unwrap();
        assert!(rust.contains("#![no_std]"));
        assert_eq!(rust.contains("extern crate alloc;"), allocated, "{rust}");
        assert!(!rust.contains("std::"));
        fixture.write("generated.rs", &rust);
        fixture.rustc(
            "generated.rs",
            &["--crate-type=rlib", "--crate-name=arem_sample"],
            "libarem_sample.rlib",
        );
        fixture.write("consumer.rs", &format!("fn main() {{ {assertions} }}"));
        fixture.rustc(
            "consumer.rs",
            &["--extern", "arem_sample=libarem_sample.rlib"],
            "consumer",
        );
        succeeds(
            Command::new(fixture.root.join("consumer"))
                .output()
                .unwrap(),
        );
    }
}

#[test]
fn portable_result_is_the_native_rust_type() {
    let mut fixture = Fixture::new(&[(
        "Main.arem",
        "open Core.Result\npub let recover value = match value with | Ok n -> n | Err _ -> 42\npub let success (n : I32) : Result<I32, Bool> = Ok n",
    )]);
    let checked = check_file(&fixture.root.join("Main.arem"), None).unwrap();
    let rust = aremc::codegen::emit_rust_no_std(&checked).unwrap();
    assert!(!rust.contains("extern crate alloc"));
    fixture.write("generated.rs", &rust);
    fixture.rustc(
        "generated.rs",
        &["--crate-type=rlib", "--crate-name=portable"],
        "libportable.rlib",
    );
    fixture.write("consumer.rs", "fn main() { assert_eq!(portable::recover(Err(false)), 42); assert_eq!(portable::success(7), Ok(7)); }");
    fixture.rustc(
        "consumer.rs",
        &["--extern", "portable=libportable.rlib"],
        "consumer",
    );
    succeeds(
        Command::new(fixture.root.join("consumer"))
            .output()
            .unwrap(),
    );
}

#[test]
fn portable_io_uses_inline_thunks_and_keeps_result_errors_as_values() {
    let mut fixture = Fixture::new(&[("Main.arem", "")]);
    let checked = aremc::project::check_bundled(&["Core".into(), "IO".into()]).unwrap();
    let rust = aremc::codegen::emit_rust_no_std(&checked).unwrap();
    assert!(rust.contains("#![no_std]"));
    assert!(!rust.contains("alloc::") && !rust.contains("extern crate alloc"));
    fixture.write("portable.rs", &rust);
    fixture.rustc(
        "portable.rs",
        &["--crate-type=rlib", "--crate-name=portable", "-Dwarnings"],
        "libportable.rlib",
    );
    fixture.write(
        "consumer.rs",
        r#"
use core::cell::Cell;
use portable::{bind, defer, pure, unsafe_perform_io};

fn main() {
    struct Owned(i32);
    let owned = Owned(21);
    let calls = Cell::new(0);
    let counter = &calls;
    let action = defer(move |()| {
        counter.set(counter.get() + 1);
        Err::<(), _>(owned)
    });
    let action = bind(action, |result| {
        counter.set(counter.get() + 1);
        pure(result.err().unwrap())
    });
    assert_eq!(calls.get(), 0);
    assert_eq!(unsafe_perform_io(action).0, 21);
    assert_eq!(calls.get(), 2);
}
"#,
    );
    fixture.rustc(
        "consumer.rs",
        &["--extern", "portable=libportable.rlib"],
        "consumer",
    );
    succeeds(
        Command::new(fixture.root.join("consumer"))
            .output()
            .unwrap(),
    );
}

#[test]
fn bundled_core_library_surfaces_do_not_reference_alloc() {
    let mut fixture = Fixture::new(&[("Main.arem", "")]);
    for module in [
        "Cmp",
        "Cmp.Ord",
        "Cmp.PartialOrd",
        "Cmp.PartialEq",
        "Clone",
        "Prelude",
        "IO",
        "Result",
        "Function",
        "Option",
        "Num",
        "Ops",
        "Bool",
    ] {
        let name = format!("Core.{module}")
            .split('.')
            .map(str::to_owned)
            .collect::<Vec<_>>();
        let checked = aremc::project::check_bundled(&name).unwrap();
        let rust = aremc::codegen::emit_rust_no_std(&checked).unwrap();
        assert!(
            !rust.contains("alloc::") && !rust.contains("extern crate alloc"),
            "{module}"
        );
        fixture.write("core_module.rs", &rust);
        fixture.rustc(
            "core_module.rs",
            &["--crate-type=rlib", "-Dwarnings"],
            "libcore_module.rlib",
        );
    }
}

#[test]
fn no_std_rejects_loaded_hosted_modules_and_explicit_std_mappings_even_if_unused() {
    for source in [
        "open Std\npub let identity (value : I32) : I32 = value",
        "open Std.IO\npub let identity (value : I32) : I32 = value",
        "foreign type Error = rust \"std::io::Error\"\npub let identity (value : I32) : I32 = value",
        "open Core.IO\nforeign output : String -> IO<Unit> = rust \"std::mem::drop\"\npub let identity (value : I32) : I32 = value",
    ] {
        let fixture = Fixture::new(&[("Main.arem", source)]);
        let checked = check_file(&fixture.root.join("Main.arem"), None).unwrap();
        let error = aremc::codegen::emit_rust_no_std(&checked).unwrap_err();
        assert!(error.diagnostic.message.contains("--no-std"), "{error}");
    }
}

#[test]
fn default_prelude_io_dependencies_do_not_force_io_into_pure_rust_libraries() {
    let mut fixture = Fixture::new(&[(
        "Main.arem",
        "pub let answer (value : I32) : I32 = value + 1",
    )]);
    let checked = check_file(&fixture.root.join("Main.arem"), None).unwrap();
    assert!(
        checked
            .project
            .modules
            .contains_key(&PathBuf::from("Core/IO.arem"))
    );
    let rust = fixture.emit().unwrap();
    assert_eq!(rust.matches("mod __arem_module_").count(), 1);
    assert!(!rust.contains("__AremType"));
    assert!(!rust.contains("__arem::Outcome"));
    succeeds(fixture.run("assert_eq!(generated::answer(41), 42);", true));
}

#[test]
fn pure_functions_in_mixed_dependencies_do_not_need_unused_declarations() {
    let mut fixture = Fixture::new(&[
        (
            "Main.arem",
            "open Shared\npub let answer (value : I32) : I32 = Shared.after value",
        ),
        (
            "Shared.arem",
            "open Core.IO\nopen Core.Result\npub type Box<'a> = Box of 'a\npub trait Marker {}\nimpl Marker for I32 {}\npub let before (value : I32) : I32 = value + 1\npub foreign read : String -> IO<Result<String, IoError>> = rust \"std::fs::read_to_string\"\npub let after (value : I32) : I32 = before value + 1",
        ),
    ]);
    succeeds(fixture.run("assert_eq!(generated::answer(40), 42);", true));
}

#[test]
fn unused_mixed_dependencies_cannot_hide_strict_top_level_initializers() {
    for initializer in [
        "let strict = unsafe_perform_io (print_line_or_panic \"do not discard\")",
        "let action = print_line_or_panic \"deferred but still initialized\"",
        "let value = 42i32",
    ] {
        let source = format!("open Core.IO\npub type Record = {{ value: I32 }}\n{initializer}");
        let fixture = Fixture::new(&[
            (
                "Main.arem",
                "open Shared\npub let answer (value : I32) : I32 = value + 1",
            ),
            ("Shared.arem", &source),
        ]);
        let error = fixture.emit().unwrap_err();
        assert!(error.path.ends_with("Shared.arem"));
        assert!(
            error.diagnostic.message.contains("top-level values"),
            "{error}"
        );
        assert!(
            error.source.as_ref().unwrap()[error.diagnostic.span.start..].starts_with(initializer)
        );
    }
}

#[test]
fn unused_foreign_implementation_evidence_is_never_silently_discarded() {
    for target in ["Error", "I32"] {
        let source = format!(
            "unopen Core.Prelude\npub pure foreign trait Clone = rust \"core::clone::Clone\" {{ let clone : &Self -> Self }}\nforeign type Error = rust \"std::io::Error\"\nforeign impl Clone for {target} {{}}"
        );
        let mut fixture = Fixture::new(&[
            (
                "Main.arem",
                "open Shared\npub let answer (value : I32) : I32 = value + 1",
            ),
            ("Shared.arem", &source),
        ]);
        let rust = fixture.emit().unwrap();
        fixture.write("generated.rs", &rust);
        fixture.files.insert(fixture.root.join("libevidence.rlib"));
        let output = Command::new("rustc")
            .current_dir(&fixture.root)
            .args([
                "--edition=2024",
                "--crate-type=rlib",
                "generated.rs",
                "-o",
                "libevidence.rlib",
            ])
            .output()
            .unwrap();
        assert_eq!(
            output.status.success(),
            target == "I32",
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn reachable_unsupported_foreign_values_cannot_resolve_to_shadowed_old_functions() {
    let fixture = Fixture::new(&[
        (
            "Main.arem",
            "open Shared\npub let answer (value : I32) : I32 = let ignored = Shared.operation value in value",
        ),
        (
            "Shared.arem",
            "open Core.IO\npub let operation (value : I32) : I32 = value + 100\npub foreign operation : I32 -> IO<I32> = rust \"std::convert::identity\"",
        ),
    ]);
    let error = fixture.emit().unwrap_err();
    assert!(error.path.ends_with("Shared.arem"));
    assert!(
        error
            .diagnostic
            .message
            .contains("requires --emit-rust-bin")
    );
    assert!(
        error.source.as_ref().unwrap()[error.diagnostic.span.start..]
            .starts_with("pub foreign operation")
    );
}

#[test]
fn constructors_cannot_resolve_to_shadowed_old_functions() {
    let mut fixture = Fixture::new(&[
        (
            "Main.arem",
            "open Shared\npub let answer (value : I32) : I32 = let ignored = Shared.Build value in value",
        ),
        (
            "Shared.arem",
            "pub let Build (value : I32) : I32 = value + 100\npub type Box = Build of I32",
        ),
    ]);
    succeeds(fixture.run("assert_eq!(generated::answer(42), 42);", true));
    assert!(!fixture.emit().unwrap().contains("100i32"));
}

#[test]
fn earlier_function_captures_survive_later_foreign_or_constructor_shadowing() {
    for source in [
        "open Core.IO\npub let operation (value : I32) : I32 = value + 1\npub let before (value : I32) : I32 = operation value\npub foreign operation : I32 -> IO<I32> = rust \"std::convert::identity\"",
        "pub let operation (value : I32) : I32 = value + 1\npub let before (value : I32) : I32 = operation value\npub type Box = operation of I32",
    ] {
        let mut fixture = Fixture::new(&[
            (
                "Main.arem",
                "open Shared\npub let answer (value : I32) : I32 = Shared.before value",
            ),
            ("Shared.arem", source),
        ]);
        succeeds(fixture.run("assert_eq!(generated::answer(41), 42);", true));
    }
}

#[test]
fn reachable_trait_calls_in_dependencies_use_checked_implementations() {
    let mut fixture = Fixture::new(&[
        (
            "Main.arem",
            "open Shared\npub let answer (value : I32) : I32 = Shared.call value",
        ),
        (
            "Shared.arem",
            "pub trait Step { let step : Self -> Self }\nimpl Step for I32 { let step value = value + 1 }\npub let call (value : I32) : I32 = Step.step value",
        ),
    ]);
    succeeds(fixture.run("assert_eq!(generated::answer(41), 42);", true));
}

#[test]
fn reachable_dependency_record_construction_is_lowered_in_libraries() {
    let mut fixture = Fixture::new(&[
        (
            "Main.arem",
            "open Shared\npub let answer (value : I32) : I32 = Shared.call value",
        ),
        (
            "Shared.arem",
            "pub type Record = { value: I32 }\npub let call (value : I32) : I32 = let ignored = { value = value } in value",
        ),
    ]);
    succeeds(fixture.run("assert_eq!(generated::answer(42), 42);", true));
    succeeds(fixture.run("assert_eq!(generated::answer(42), 42);", false));
}

#[test]
fn selective_opens_and_unopens_preserve_native_library_resolution() {
    let mut fixture = Fixture::new(&[
        (
            "Main.arem",
            "unopen Core.Prelude (abs)\nopen A (step)\nlet earlier x = step x\nunopen A (step)\nopen B (step)\nunopen A\npub let answer x = earlier x + step x + A.step x + Core.Prelude.abs x\nlet step x = x + 100\nunopen B (step)\npub let local x = step x",
        ),
        (
            "A.arem",
            "pub let step x = x + 1\npub let unused x = x + 1000",
        ),
        ("B.arem", "pub let step x = x + 10"),
    ]);
    succeeds(fixture.run(
        "assert_eq!(generated::answer(2), 20); assert_eq!(generated::local(2), 102);",
        true,
    ));
}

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
        fs::write(&path, support::hosted_source(contents).as_bytes()).unwrap();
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
        "pub let rec factorial n = if n = 0 then 1 else n * factorial (n - 1)\npub let adjust x = let x = x + 1 in let x = x * 2 in +x\npub let quotient x y = x / y\npub let neq x y = x <> y",
    )]);
    succeeds(fixture.run("assert_eq!(generated::factorial(6), 720); assert_eq!(generated::adjust(4), 10); assert_eq!(generated::quotient(9, 2), 4); assert!(generated::neq(1, 2));", false));
}

#[test]
fn strings_characters_unit_and_repeated_values_use_native_rust_types() {
    let mut fixture = Fixture::new(&[(
        "Main.arem",
        r#"
pub let choose flag (a : &String) (_ : Unit) = if flag then a else a
pub let reuse (text : &String) = choose false (choose true text ()) ()
pub let text (_ : Unit) = "quote: \"\nslash: \\ λ"
pub let character (_ : Unit) = 'λ'
pub let unit (_ : Unit) = ()
"#,
    )]);
    succeeds(fixture.run(r#"assert_eq!(generated::reuse(&String::from("hello")), "hello"); assert_eq!(generated::text(()), "quote: \"\nslash: \\ λ"); assert_eq!(generated::character(()), 'λ'); let _: () = generated::unit(());"#, false));
}

#[test]
fn source_imports_lower_to_rust_modules_and_fully_applied_native_calls() {
    let mut fixture = Fixture::new(&[
        (
            "Main.arem",
            "open Math.Arithmetic\npub let calculate (x : I32) = Math.Arithmetic.square (add x 1)",
        ),
        (
            "Math/Arithmetic.arem",
            "pub let add x y = x + y\npub let square (x : I32) = x * x",
        ),
    ]);
    succeeds(fixture.run("assert_eq!(generated::calculate(6), 49);", false));
}

#[test]
fn opened_names_shadow_without_changing_earlier_calls_or_qualified_names() {
    let mut fixture = Fixture::new(&[
        (
            "Main.arem",
            "open First\npub let before x = step x\nopen Second\npub let after x = step x\npub let qualified x = First.step x",
        ),
        ("First.arem", "pub let step x = x + 1"),
        ("Second.arem", "pub let step x = x + 2"),
    ]);
    succeeds(fixture.run("assert_eq!(generated::before(0), 1); assert_eq!(generated::after(0), 2); assert_eq!(generated::qualified(0), 1);", false));
}

#[test]
fn function_and_parameter_shadowing_preserves_lexical_resolution() {
    let mut fixture = Fixture::new(&[(
        "Main.arem",
        "pub let value x = x + 1\npub let prior x = value x\npub let value x = x + 2\npub let current x = value x\npub let local (value : I32) = value + 3\npub let apostrophe (x' : I32) = let y' = x' + 1 in y'",
    )]);
    succeeds(fixture.run("assert_eq!(generated::prior(0), 1); assert_eq!(generated::value(0), 2); assert_eq!(generated::current(0), 2); assert_eq!(generated::local(0), 3); assert_eq!(generated::apostrophe(0), 1);", false));
}

#[test]
fn rust_keywords_in_exported_names_are_raw_identifiers() {
    let mut fixture = Fixture::new(&[("Main.arem", "pub let loop x = x + 1")]);
    succeeds(fixture.run("assert_eq!(generated::r#loop(1), 2);", false));
}

#[test]
fn boolean_operators_short_circuit_and_conditionals_do_not_evaluate_other_branches() {
    let mut fixture = Fixture::new(&[(
        "Main.arem",
        "pub let and_safe x = false && (1 / x = 0)\npub let or_safe x = true || (1 / x = 0)\npub let branch x = if true then x else 1 / 0",
    )]);
    succeeds(fixture.run("assert!(!generated::and_safe(0)); assert!(generated::or_safe(0)); assert_eq!(generated::branch(5), 5);", false));
}

#[test]
fn integer_arithmetic_wraps_but_division_still_traps_with_overflow_checks_disabled() {
    let mut fixture = Fixture::new(&[(
        "Main.arem",
        "pub let increment x = x + 1\npub let divide x y = x / y\npub let negate x = -x\npub let subtract x y = x - y\npub let multiply x y = x * y\npub let strict x = let unused = 1 / x in 42",
    )]);
    succeeds(fixture.run("assert_eq!(generated::increment(i32::MAX), i32::MIN); assert!(std::panic::catch_unwind(|| generated::divide(1, 0)).is_err()); assert!(std::panic::catch_unwind(|| generated::divide(i32::MIN, -1)).is_err()); assert_eq!(generated::negate(i32::MIN), i32::MIN); assert_eq!(generated::subtract(i32::MIN, 1), i32::MAX); assert_eq!(generated::multiply(i32::MAX, 2), -2); assert!(std::panic::catch_unwind(|| generated::strict(0)).is_err());", false));
}

#[test]
fn separately_compiled_library_and_consumer_respect_the_overflow_configuration() {
    for checks in ["on", "off"] {
        let mut fixture = Fixture::new(&[("Main.arem", "pub let increment x = x + 1")]);
        fixture.write("generated.rs", &fixture.emit().unwrap());
        fixture.rustc(
            "generated.rs",
            &[
                "--crate-type=rlib",
                "--crate-name=arem_sample",
                "-C",
                &format!("overflow-checks={checks}"),
                "-C",
                "opt-level=3",
            ],
            "libarem_sample.rlib",
        );
        let assertion = if checks == "on" {
            "assert!(std::panic::catch_unwind(|| arem_sample::increment(i32::MAX)).is_err());"
        } else {
            "assert_eq!(arem_sample::increment(i32::MAX), i32::MIN);"
        };
        fixture.write("harness.rs", &format!("fn main() {{ {assertion} }}"));
        fixture.rustc(
            "harness.rs",
            &[
                "--extern",
                "arem_sample=libarem_sample.rlib",
                "-C",
                &format!("overflow-checks={checks}"),
            ],
            "program",
        );
        succeeds(Command::new(fixture.root.join("program")).output().unwrap());
    }
}

#[test]
fn unsupported_checked_features_get_backend_diagnostics() {
    for (source, message) in [
        (
            "pub let returned (f : I32 -> I32) = f",
            "higher-order function types",
        ),
        ("pub let answer = 42", "top-level values"),
        (
            "pub let add x y = x + y\npub let partial x = let f = add x in f 1",
            "partial",
        ),
        (
            "pub let f x = let local y = y + 1 in local x",
            "local function bindings",
        ),
        (
            "pub let f x = let local = fun y -> y + 1 in local x",
            "anonymous functions",
        ),
        (
            "pub let add x y = x + y\npub let f x = let alias = add in alias x 1",
            "first-class function values",
        ),
        (
            "pub let a x = x + 1\npub let f x = (if true then a else a) x",
            "only named",
        ),
        (
            "pub type IO<'a> = IO of (Unit -> 'a)\npub let rec action (x : Unit) : IO<Unit> = action x",
            "higher-order function types",
        ),
        (
            "pub let main = let rec loop x = loop x in loop ()",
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
        let fixture = Fixture::new(&[("Main.arem", &format!("pub let {name} (x : I32) = x"))]);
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
        (
            "Main.arem",
            "open Shared\npub let use x = Shared.id (x + 1)",
        ),
        (
            "Shared.arem",
            "pub let id (x : I32) : I32 = let local = fun value -> value in local x",
        ),
    ]);
    let error = fixture.emit().unwrap_err();
    assert!(error.path.ends_with("Shared.arem"));
    assert!(error.diagnostic.message.contains("anonymous functions"));
}

#[test]
fn output_is_deterministic_and_independent_of_absolute_source_paths() {
    let files = [
        ("Main.arem", "open Shared\npub let use x = add x 1"),
        ("Shared.arem", "pub let add x y = x + y"),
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
        "open Core.Bool\nopen Core.Cmp\nopen Core.Num\npub let not_value value = Core.Bool.not value\npub let both a b = and_ a b\npub let either a b = or_ a b\npub let smaller a b = min a b\npub let larger a b = max a b\npub let magnitude value = abs value\npub let sign value = signum value",
    )]);
    succeeds(fixture.run("assert!(!generated::not_value(true)); assert!(generated::not_value(false)); assert!(!generated::both(true, false)); assert!(generated::both(true, true)); assert!(generated::either(false, true)); assert!(!generated::either(false, false)); assert_eq!(generated::smaller(i32::MIN, i32::MAX), i32::MIN); assert_eq!(generated::larger(i32::MIN, i32::MAX), i32::MAX); assert_eq!(generated::magnitude(-42), 42); assert_eq!(generated::magnitude(0), 0); assert_eq!(generated::sign(i32::MIN), -1); assert_eq!(generated::sign(0), 0); assert_eq!(generated::sign(i32::MAX), 1); assert_eq!(generated::magnitude(i32::MIN), i32::MIN);", true));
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
        "open Core.Bool\npub let strict_and value = and_ false (1 / value = 0)\npub let strict_or value = or_ true (1 / value = 0)\npub let short_and value = false && (1 / value = 0)",
    )]);
    succeeds(fixture.run("assert!(std::panic::catch_unwind(|| generated::strict_and(0)).is_err()); assert!(std::panic::catch_unwind(|| generated::strict_or(0)).is_err()); assert!(!generated::short_and(0));", false));
}

#[test]
fn tree_shaking_omits_dead_imported_functions_and_entire_dead_modules() {
    let mut fixture = Fixture::new(&[
        (
            "Main.arem",
            "open Used\nopen Unused\npub let run x = Used.increment x",
        ),
        (
            "Used.arem",
            "pub let increment x = x + 1\npub let dead x = x / 0",
        ),
        ("Unused.arem", "pub let polymorphic x = x"),
    ]);
    let rust = fixture.emit().unwrap();
    assert_eq!(rust.matches("pub fn ").count(), 2);
    let checked = check_file(&fixture.root.join("Main.arem"), None).unwrap();
    let unused = checked
        .project
        .order
        .iter()
        .position(|path| path.ends_with("Unused.arem"))
        .unwrap();
    assert!(!rust.contains(&format!("mod __arem_module_{unused} {{")));
    assert_eq!(rust.matches("mod __arem_module_").count(), 2);
    succeeds(fixture.run("assert_eq!(generated::run(41), 42);", false));
}

#[test]
fn core_prelude_emits_only_the_used_wrapper_and_its_implementation() {
    let mut fixture = Fixture::new(&[(
        "Main.arem",
        "open Core.Prelude\npub let bounded x = min x 10",
    )]);
    let rust = fixture.emit().unwrap();
    assert_eq!(rust.matches("pub fn ").count(), 3); // entry -> prelude min -> comparison min
    assert_eq!(rust.matches("mod __arem_module_").count(), 3);
    assert!(!rust.contains("::core::ops::Neg::neg"));
    succeeds(fixture.run(
        "assert_eq!(generated::bounded(100), 10); assert_eq!(generated::bounded(3), 3);",
        true,
    ));
}

#[test]
fn every_public_entry_export_is_a_tree_shaking_root() {
    let fixture = Fixture::new(&[(
        "Main.arem",
        "pub let first x = x + 1\npub let second x = x - 1",
    )]);
    let rust = fixture.emit().unwrap();
    assert_eq!(rust.matches("pub fn ").count(), 2);
    assert!(rust.contains("as r#first;"));
    assert!(rust.contains("as r#second;"));
}

#[test]
fn shadowed_unreferenced_definitions_are_not_export_roots() {
    let mut fixture =
        Fixture::new(&[("Main.arem", "pub let value x = x\npub let value x = x + 2")]);
    let rust = fixture.emit().unwrap();
    assert_eq!(rust.matches("pub fn ").count(), 1);
    assert!(!rust.contains("__arem_binding_0"));
    succeeds(fixture.run("assert_eq!(generated::value(0), 2);", false));
}

#[test]
fn reachable_recursion_is_emitted_once_and_dead_recursion_is_omitted() {
    let mut fixture = Fixture::new(&[
        ("Main.arem", "open Helpers\npub let run x = count x"),
        (
            "Helpers.arem",
            "pub let rec count x = if x = 0 then 0 else count (x - 1)\npub let rec dead x = dead x",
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
            "open Helpers\npub let run x = let ignored = explode x in 42",
        ),
        (
            "Helpers.arem",
            "pub let explode x = 1 / x\npub let unrelated x = x + 1",
        ),
    ]);
    let rust = fixture.emit().unwrap();
    assert_eq!(rust.matches("pub fn ").count(), 2);
    assert!(rust.contains("::core::ops::Div::div"));
    succeeds(fixture.run("assert_eq!(generated::run(1), 42); assert!(std::panic::catch_unwind(|| generated::run(0)).is_err());", false));
}

#[test]
fn tree_shaking_never_hides_frontend_errors_in_unused_imports() {
    let fixture = Fixture::new(&[
        ("Main.arem", "open Broken\npub let run x = x + 1"),
        ("Broken.arem", "pub let unused (x : I32) = x + true"),
    ]);
    let error = fixture.emit().unwrap_err();
    assert!(error.path.ends_with("Broken.arem"));
    assert!(error.diagnostic.message.contains("type mismatch"));
}

#[test]
fn unsupported_top_level_initializers_are_not_silently_discarded() {
    let fixture = Fixture::new(&[
        ("Main.arem", "open Helpers\npub let run x = x + 1"),
        ("Helpers.arem", "pub let unused = 1 / 0"),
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
            "open Helpers\npub let run x = if true then live x else other x",
        ),
        (
            "Helpers.arem",
            "pub let live x = x + 1\npub let other x = x * 2",
        ),
    ]);
    let rust = fixture.emit().unwrap();
    assert_eq!(rust.matches("pub fn ").count(), 3);
    assert!(rust.contains("::core::ops::Mul::mul"));
    succeeds(fixture.run("assert_eq!(generated::run(1), 2);", false));
}

#[test]
fn shared_callees_are_emitted_once_across_multiple_export_roots() {
    let mut fixture = Fixture::new(&[
        (
            "Main.arem",
            "open Shared\npub let first x = increment x\npub let second x = increment x",
        ),
        ("Shared.arem", "pub let increment x = x + 1"),
    ]);
    let rust = fixture.emit().unwrap();
    assert_eq!(rust.matches("pub fn ").count(), 3);
    assert_eq!(rust.matches("::core::ops::Add::add").count(), 1);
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
            "open Shared\npub let run (increment : I32) = increment + 1",
        ),
        ("Shared.arem", "pub let increment x = x + 10"),
    ]);
    assert_eq!(fixture.emit().unwrap().matches("pub fn ").count(), 1);
    succeeds(fixture.run("assert_eq!(generated::run(41), 42);", false));
}

#[test]
fn only_pub_entry_bindings_are_rust_exports_but_private_helpers_remain_callable() {
    let mut fixture = Fixture::new(&[(
        "Main.arem",
        "let hidden x = x + 1\nlet dead x = x * 100\npub let visible x = hidden x",
    )]);
    let rust = fixture.emit().unwrap();
    assert!(rust.contains("as r#visible;"));
    assert!(!rust.contains("as r#hidden;"));
    assert!(!rust.contains("as r#dead;"));
    assert_eq!(rust.matches("pub fn ").count(), 2);
    succeeds(fixture.run("assert_eq!(generated::visible(41), 42);", true));
    let fixture = Fixture::new(&[("Main.arem", "let hidden x = x + 1")]);
    assert!(!fixture.emit().unwrap().contains("pub fn "));
}
