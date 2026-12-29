//! Visibility and export-surface tests.

use super::*;

#[test]
fn private_bindings_cannot_be_imported_and_private_shadowing_revokes_exports() {
    for name in ["hidden", "Library.hidden"] {
        let source = format!("open Library\nlet answer = {name} 1");
        let fixture = Fixture::new(&[
            ("Main.arem", &source),
            (
                "Library.arem",
                "let hidden x = x + 1\npub let visible x = hidden x",
            ),
        ]);
        assert!(
            fixture
                .check()
                .unwrap_err()
                .diagnostic
                .message
                .contains("unbound value")
        );
    }
    let fixture = Fixture::new(&[
        ("Main.arem", "open Library\nlet answer = visible 1"),
        (
            "Library.arem",
            "let hidden x = x + 1\npub let visible x = hidden x",
        ),
    ]);
    assert_eq!(types(&fixture.check().unwrap()), ["I32"]);
    let fixture = Fixture::new(&[
        ("Main.arem", "open Library\nlet answer = value 1"),
        (
            "Library.arem",
            "pub let value x = x + 1\nlet value x = x + 2",
        ),
    ]);
    assert!(
        fixture
            .check()
            .unwrap_err()
            .diagnostic
            .message
            .contains("unbound value `value`")
    );
}

#[test]
fn public_types_export_constructors_unless_opaque() {
    let fixture = Fixture::new(&[
        (
            "Main.arem",
            "open Library\nlet value : Box<I32> = Box 42\nlet answer = match value with | Box number -> number",
        ),
        ("Library.arem", "pub type Box<'a> = Box of 'a"),
    ]);
    assert_eq!(
        types(&fixture.check().unwrap()),
        ["Library.Box<I32>", "I32"]
    );
    for declaration in [
        "type Box<'a> = Box of 'a",
        "pub opaque type Box<'a> = Box of 'a",
    ] {
        let fixture = Fixture::new(&[
            ("Main.arem", "open Library\nlet value = Box 42"),
            ("Library.arem", declaration),
        ]);
        assert!(
            fixture
                .check()
                .unwrap_err()
                .diagnostic
                .message
                .contains("unbound value `Box`")
        );
    }
}

#[test]
fn public_interfaces_reject_private_types_including_inferred_signatures() {
    for source in [
        "type Hidden = Hidden of I32\npub let leak x = Hidden x",
        "type Hidden = Hidden of I32\npub let consume (value : Hidden) = 1",
        "type Hidden = Hidden of I32\npub type Leaky = Leaky of Hidden",
        "type Hidden = Hidden of I32\npub trait Leaky { type Action<'a>; let consume : Hidden -> I32 }",
        "open Core.IO\nopen Core.Result\nforeign type Hidden = rust \"std::io::Error\"\npub foreign leak : String -> IO<Result<Unit, Hidden>> = rust \"__arem::write_line\"",
        "open Core.IO\nforeign type Hidden = rust \"std::io::Error\"\npub foreign leak : String -> IO<Hidden> = rust \"external::leak\"",
    ] {
        let fixture = Fixture::new(&[("Main.arem", source)]);
        let error = fixture.check().unwrap_err();
        assert!(
            error
                .diagnostic
                .message
                .contains("public interface exposes private type"),
            "{source}\n{error}"
        );
    }
    let fixture = Fixture::new(&[
        ("Main.arem", "open Library\nlet answer = reveal (create 42)"),
        (
            "Library.arem",
            "type Hidden = Hidden of I32\npub opaque type Public = Public of Hidden\npub let create x = Public (Hidden x)\npub let reveal value = match value with | Public hidden -> match hidden with | Hidden number -> number",
        ),
    ]);
    assert_eq!(types(&fixture.check().unwrap()), ["I32"]);
}

#[test]
fn foreign_and_trait_declarations_also_require_pub() {
    for declaration in [
        "foreign copy : String -> IO<String> = rust \"std::convert::identity\"",
        "pub foreign copy : String -> IO<String> = rust \"std::convert::identity\"",
    ] {
        let dependency = format!("open Core.IO\n{declaration}");
        let fixture = Fixture::new(&[
            (
                "Main.arem",
                "open Alloc.String (from)\nopen Library\nlet action = copy (String.from \"text\")",
            ),
            ("Library.arem", &dependency),
        ]);
        assert_eq!(fixture.check().is_ok(), declaration.starts_with("pub"));
    }
    let fixture = Fixture::new(&[
        (
            "Main.arem",
            "open Library\ntype Local<'a> = Local of 'a\nimpl<'a> Hidden for Local<'a> { type Action<'a> = Local<'a>; let pure value = Local value }",
        ),
        (
            "Library.arem",
            "trait Hidden { type Action<'a>; let pure : 'a -> Action<'a> }",
        ),
    ]);
    assert!(
        fixture
            .check()
            .unwrap_err()
            .diagnostic
            .message
            .contains("unknown trait `Hidden`")
    );
}

#[test]
fn private_monad_instances_do_not_pollute_unrelated_instance_selection() {
    let fixture = Fixture::new(&[
        (
            "Main.arem",
            "open Core.IO\nopen Library\nlet sequence action next = let* value = action in next value",
        ),
        (
            "Library.arem",
            "open Core.Monad\ntype Box<'a> = Box of 'a\nimpl<'a> Monad for Box<'a> { type Action<'a> = Box<'a>; let pure value = Box value; let bind (action : Box<'a>) = fun once (next : FnOnce<'a, Box<'b>>) -> match action with | Box value -> next value }",
        ),
    ]);
    assert_eq!(
        types(&fixture.check().unwrap()),
        ["IO<'a> -> ('a -> IO<'b>) -> IO<'b>"]
    );
}
