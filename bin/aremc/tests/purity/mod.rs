//! Purity, strictness, and dependency shadowing tests.

use super::*;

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
        "Num.Convert",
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
        "let strict = let ignored = unsafe_perform_io (print_line_or_panic \"do not discard\") in (1, pure ())",
        "let action = print_line_or_panic \"deferred but still initialized\"",
        "let value = ({ value = 42i32 }, fun (value : I32) -> value)",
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
            "open Core.IO\npub let operation (value : I32) : I32 = value + 100\npub foreign operation : I32 -> I32 -> IO<I32> = rust \"core::cmp::max\"",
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
