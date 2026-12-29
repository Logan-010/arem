//! Rust-consumer-facing code generation tests.

use super::*;

#[test]
fn generated_native_library_can_be_called_from_a_separate_rust_crate() {
    let mut fixture =
        Fixture::new(&[("Main.arem", include_str!("../../../../examples/Math.arem"))]);
    succeeds(fixture.run(
        "assert_eq!(generated::add(20, 22), 42); assert_eq!(generated::square(7), 49);",
        true,
    ));
}

#[test]
fn documented_rust_consumer_compiles_and_prints_the_expected_answer() {
    let mut fixture =
        Fixture::new(&[("Main.arem", include_str!("../../../../examples/Math.arem"))]);
    fixture.write("generated.rs", &fixture.emit().unwrap());
    fixture.rustc(
        "generated.rs",
        &["--crate-type=rlib", "--crate-name=arem_math"],
        "libarem_math.rlib",
    );
    fixture.write(
        "consumer.rs",
        include_str!("../../../../examples/rust_consumer.rs"),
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
open Alloc.String (from)
pub let choose flag (a : &String) (_ : Unit) = if flag then a else a
pub let reuse (text : &String) = choose false (choose true text ()) ()
pub let text (_ : Unit) = (String.from "quote: \"\nslash: \\ λ")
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
            "pub let returned (f : I32 -> I32 -> I32 -> I32) = f",
            "higher-order function types",
        ),
        (
            "open Alloc.String (from)\nlet owner = 42i32\npub let answer = (&owner, (String.from \"owned\"))",
            "top-level values",
        ),
        (
            "pub let add x y = x + y\npub let partial x = let f = add x in f 1",
            "polymorphic local callable values",
        ),
        (
            "pub let f x = let rec local y = local y in local x",
            "recursive local function bindings",
        ),
        (
            "pub let f (x : I32) = let local = fun y -> y in local x",
            "polymorphic local callable values",
        ),
        (
            "pub let add x y = x + y\npub let f x = let alias = add in alias x 1",
            "first-class function values",
        ),
        (
            "pub let choose (f : I32 -> I32 -> I32 -> I32) (g : I32 -> I32 -> I32 -> I32) x = (if true then f else g) x 1 2",
            "runtime-selected library callables require a supported one- or two-stage signature",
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
    assert!(
        error
            .diagnostic
            .message
            .contains("polymorphic local callable values")
    );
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
    let mut fixture =
        Fixture::new(&[("Main.arem", include_str!("../../../../examples/Core.arem"))]);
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
