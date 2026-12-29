//! Reachability and tree-shaking tests.

use super::*;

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
fn dead_non_entry_types_generics_and_impl_targets_are_pruned() {
    let mut fixture = Fixture::new(&[
        (
            "Main.arem",
            "open Shared\npub let run (x : I32) : I32 = Shared.combine2 x",
        ),
        (
            "Shared.arem",
            "pub type Dead = { value: I32 }\npub trait Combo { let combo : Self -> I32 }\nimpl Combo for I32 { let combo x = x + 1 }\nimpl Combo for String { let combo _ = 0 }\npub let combine2 (x : I32) : I32 = Combo.combo x\npub let identity (x : 'a) : 'a = x",
        ),
    ]);
    let rust = fixture.emit().unwrap();
    // The dead record type, the unused generic function, and the
    // unreferenced String implementation leave no trace.
    assert!(!rust.contains("r#Dead"));
    assert!(!rust.contains("identity"));
    assert!(!rust.contains("string::String"));
    // The used I32 implementation stays reachable and correct.
    succeeds(fixture.run("assert_eq!(generated::run(41), 42);", false));
}

#[test]
fn dead_non_entry_traits_leave_no_trait_definitions() {
    let fixture = Fixture::new(&[
        (
            "Main.arem",
            "open Shared\npub let run (x : I32) : I32 = x + 1",
        ),
        (
            "Shared.arem",
            "pub trait Combo { let combo : Self -> I32 }\nimpl Combo for I32 { let combo x = x + 1 }\nimpl Combo for String { let combo _ = 0 }",
        ),
    ]);
    let rust = fixture.emit().unwrap();
    assert!(!rust.contains("pub trait"));
    assert!(!rust.contains("Combo"));
    assert!(!rust.contains("string::String"));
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
    for source in [
        "open Alloc.String (from)\nopen Core.IO\npub let unused = (1 / 0, ((String.from \"owned\"), pure ()))",
        "open Core.Option\npub type Holder<'a> = { value: 'a }\npub let unused = { value = None }",
        "pub type Holder<'a> = { value: 'a }\nlet base = 42i32\npub let unused : Holder<(&I32)> = { value = &base }",
        "pub type Payload<'a> = Wrapped of 'a\nlet base = 42i32\npub let unused : Payload<(&I32)> = Wrapped (&base)",
    ] {
        let fixture = Fixture::new(&[
            ("Main.arem", "open Helpers\npub let run x = x + 1"),
            ("Helpers.arem", source),
        ]);
        let error = fixture.emit().unwrap_err();
        assert!(error.path.ends_with("Helpers.arem"));
        assert!(
            error.diagnostic.message.contains("top-level values"),
            "{error}"
        );
    }
}
