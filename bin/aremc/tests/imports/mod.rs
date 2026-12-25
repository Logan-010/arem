//! Selective import, unopen, and re-export tests.

use super::*;

#[test]
fn bundled_entries_check_under_canonical_names_without_project_sources() {
    for core in aremc::stdlib::CORE_MODULES {
        let name: Vec<_> = core.name.iter().map(|part| (*part).to_owned()).collect();
        let checked = aremc::project::check_core(&name).unwrap();
        assert_eq!(checked.project.entry, PathBuf::from(core.path));
        assert_eq!(
            checked.project.modules[&checked.project.entry].source,
            core.source
        );
        assert_eq!(checked.project.order.last(), Some(&checked.project.entry));
        assert_eq!(checked.project.modules.len(), checked.modules.len());
        for binding in &checked.entry().bindings {
            assert!(!binding.to_string().contains("Standalone."));
        }
    }
}

#[test]
fn bundled_entry_names_are_validated_against_the_registry() {
    for name in ["Core.Missing", "core.Cmp", "Core.cmp", "../Core.Cmp", ""] {
        let name: Vec<_> = name.split('.').map(str::to_owned).collect();
        let error = aremc::project::check_core(&name).unwrap_err();
        assert!(error.to_string().contains("unknown Core module"));
    }
}

#[test]
fn selective_prelude_unopen_preserves_other_and_qualified_names() {
    let fixture = Fixture::new(&[(
        "Main.arem",
        "unopen Core.Prelude (abs)\nlet x = min 1 2\nlet y = Core.Prelude.abs (-3)",
    )]);
    fixture.check().unwrap();
    let fixture = Fixture::new(&[("Main.arem", "unopen Core.Prelude (abs)\nlet x = abs 3")]);
    assert!(
        fixture
            .check()
            .unwrap_err()
            .to_string()
            .contains("unbound value `abs`")
    );
}

#[test]
fn io_type_can_be_imported_and_hidden_independently_of_values() {
    Fixture::new(&[(
        "Main.arem",
        "open Core.IO (IO)\nlet identity (action : IO<Unit>) = action",
    )])
    .check()
    .unwrap();
    let fixture = Fixture::new(&[("Main.arem", "open Core.IO (IO)\nlet action = pure ()")]);
    assert!(
        fixture
            .check()
            .unwrap_err()
            .to_string()
            .contains("unbound value `pure`")
    );
    Fixture::new(&[("Main.arem", "open Core.IO\nunopen Core.IO (IO)\nlet action = pure ()\nlet identity (action : Core.IO.IO<Unit>) = action")]).check().unwrap();
    let fixture = Fixture::new(&[(
        "Main.arem",
        "open Core.IO\nunopen Core.IO (IO)\nlet identity (action : IO<Unit>) = action",
    )]);
    assert!(
        fixture
            .check()
            .unwrap_err()
            .to_string()
            .contains("unknown type `IO`")
    );
}

#[test]
fn selective_wrapper_imports_and_removals_separate_namespaces() {
    let library = "pub type Box<'a> = Box of 'a\npub let wrap value = Box value";
    let cases = [
        ("open Library (Box)\nlet f (x : Box<I32>) = x", None),
        (
            "open Library (Box)\nlet x = Box 1",
            Some("unbound value `Box`"),
        ),
        ("open Library (Box (Box))\nlet x = Box 1", None),
        (
            "open Library (Box (Box))\nlet f (x : Box<I32>) = x",
            Some("unknown type `Box`"),
        ),
        (
            "open Library (Box, Box (Box))\nlet x : Box<I32> = Box 1",
            None,
        ),
        ("open Library\nunopen Library (Box)\nlet x = Box 1", None),
        (
            "open Library\nunopen Library (Box)\nlet f (x : Box<I32>) = x",
            Some("unknown type `Box`"),
        ),
        (
            "open Library\nunopen Library (Box (Box))\nlet f (x : Box<I32>) = x",
            None,
        ),
        (
            "open Library\nunopen Library (Box (Box))\nlet x = Box 1",
            Some("unbound value `Box`"),
        ),
        (
            "open Library\nunopen Library (Box, Box (Box))\nlet x : Library.Box<I32> = Library.Box 1",
            None,
        ),
        ("open Library (wrap)\nlet x = Library.Box 1", None),
        (
            "open Library (wrap)\nlet x : Library.Box<I32> = wrap 1",
            None,
        ),
    ];
    for (source, expected) in cases {
        let fixture = Fixture::new(&[("Main.arem", source), ("Library.arem", library)]);
        match expected {
            None => {
                fixture
                    .check()
                    .unwrap_or_else(|error| panic!("{source}\n{error}"));
            }
            Some(message) => assert!(
                fixture.check().unwrap_err().to_string().contains(message),
                "{source}"
            ),
        }
    }
}

#[test]
fn selective_imports_validate_public_names_and_constructor_ownership() {
    let library = "pub type Box<'a> = Box of 'a\npub type Other = Other\npub opaque type Secret = Secret\nlet hidden = 1";
    for directive in ["open", "unopen"] {
        for (selector, message) in [
            ("missing", "exports no name `missing`"),
            ("hidden", "exports no name `hidden`"),
            ("Box (Other)", "exports no constructor `Other`"),
            ("Secret (Secret)", "exports no constructor `Secret`"),
            ("Missing (Box)", "exports no type `Missing`"),
        ] {
            let source = format!("open Library\n{directive} Library ({selector})");
            let fixture = Fixture::new(&[("Main.arem", &source), ("Library.arem", library)]);
            let error = fixture.check().unwrap_err();
            assert!(error.to_string().contains(message), "{source}\n{error}");
            assert_eq!(error.diagnostic.span.start, "open Library\n".len());
        }
    }
}

#[test]
fn unopen_respects_local_names_later_imports_and_source_order() {
    for source in [
        "open A\nlet value = 3\nunopen A (value)\nlet answer = value",
        "open A\nopen B\nunopen A\nlet answer = value",
        "open A\nlet before = value\nunopen A\nlet after = A.value\nopen A (value)\nlet again = value",
        "open A (value)\nunopen A (value)\nunopen A (value)\nopen A (value)\nlet again = value",
        "open A\ntype Thing = Thing\nunopen A (Thing, Thing (Thing))\nlet x : Thing = Thing",
    ] {
        Fixture::new(&[
            ("Main.arem", source),
            ("A.arem", "pub let value = 1\npub type Thing = Thing"),
            ("B.arem", "pub let value = 2"),
        ])
        .check()
        .unwrap();
    }
    for source in [
        "unopen A\nopen A",
        "open A\nunopen A\nlet x = value",
        "let x = A.value\nopen A (value)",
        "open A\nopen B\nunopen B\nlet x = value",
    ] {
        assert!(
            Fixture::new(&[("Main.arem", source), ("A.arem", "pub let value = 1")])
                .check()
                .is_err(),
            "{source}"
        );
    }
}

#[test]
fn selective_trait_import_and_removal() {
    let library = "pub trait Family { type Action<'a>; let pure : 'a -> Action<'a> }";
    for (directive, succeeds) in [
        ("open Library (Family)", true),
        ("open Library (Family)\nunopen Library (Family)", false),
    ] {
        let source = format!(
            "{directive}\ntype Box<'a> = Box of 'a\nimpl<'a> Family for Box<'a> {{ type Action<'b> = Box<'b>; let pure x = Box x }}"
        );
        let result = Fixture::new(&[("Main.arem", &source), ("Library.arem", library)]).check();
        assert_eq!(result.is_ok(), succeeds, "{result:?}");
    }
}

#[test]
fn public_open_reexports_values_types_and_constructors() {
    let library = "pub let value = 1\npub type Thing = Thing of I32\npub let other = 2";
    let facade = "open public Library";
    for source in [
        "open Facade\nlet answer = value",
        "open Facade\nlet thing : Thing = Thing 3\nlet pair = (value, Thing 1)",
    ] {
        let fixture = Fixture::new(&[
            ("Main.arem", source),
            ("Facade.arem", facade),
            ("Library.arem", library),
        ]);
        fixture.check().unwrap();
    }
    // A whole-module re-export does not widen the facade's surface: the
    // facade's other bindings stay out, and unselected library names never
    // leak through it.
    let facade = "open public Library (value, Thing, Thing (Thing))";
    for source in [
        "open Facade\nlet answer = value",
        "open Facade\nlet thing : Thing = Thing 3",
    ] {
        Fixture::new(&[
            ("Main.arem", source),
            ("Facade.arem", facade),
            ("Library.arem", library),
        ])
        .check()
        .unwrap();
    }
    // The facade's surface is exactly its re-exports: whole-module opens
    // simply select nothing more, and explicit selectors name-check.
    for source in ["open Facade\nlet leaked = other", "open Facade (other)"] {
        let error = Fixture::new(&[
            ("Main.arem", source),
            ("Facade.arem", "open public Library (value)"),
            ("Library.arem", library),
        ])
        .check()
        .unwrap_err();
        let message = if source.contains("(other)") {
            "exports no name `other`"
        } else {
            "`other`"
        };
        assert!(error.to_string().contains(message), "{source}\n{error}");
    }
}

#[test]
fn public_open_reexport_chains_resolve_through_every_facade() {
    let library = "pub let value = 1\npub type Thing = Thing\npub let make : Thing = Thing";
    let files = [
        (
            "Main.arem",
            "open Third\nlet thing : Thing = make\nlet answer = value",
        ),
        ("Third.arem", "open public Second"),
        ("Second.arem", "open public First"),
        ("First.arem", "open public Library"),
        ("Library.arem", library),
    ];
    Fixture::new(&files).check().unwrap();
}

#[test]
fn public_open_selectors_reject_traits_but_whole_module_opens_skip_them() {
    let library =
        "pub let value = 1\npub trait Family { type Action<'a>; let pure : 'a -> Action<'a> }";
    let error = Fixture::new(&[
        ("Main.arem", "open Facade\nlet answer = value"),
        ("Facade.arem", "open public Library (value, Family)"),
        ("Library.arem", library),
    ])
    .check()
    .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("re-exports cannot carry trait `Family`"),
        "{error}"
    );
    // A whole-module re-export silently leaves traits behind: the facade
    // opens them locally, but downstream modules cannot import them.
    let facade = "open public Library\nlet local = value + 1";
    let main = "open Facade\nlet answer = value";
    Fixture::new(&[
        ("Main.arem", main),
        ("Facade.arem", facade),
        ("Library.arem", library),
    ])
    .check()
    .unwrap();
    let error = Fixture::new(&[
        ("Main.arem", "open Facade (Family)"),
        ("Facade.arem", "open public Library"),
        ("Library.arem", library),
    ])
    .check()
    .unwrap_err();
    assert!(
        error.to_string().contains("exports no name `Family`"),
        "{error}"
    );
}

#[test]
fn public_open_follows_last_wins_shadowing_and_unopen_keeps_the_reexport() {
    let library = "pub let value = 1\npub let other = 2";
    // A later public binding in the facade replaces the re-export, the
    // forwarding style Core.Prelude uses today.
    let facade = "open public Library (value)\npub let value = 99";
    Fixture::new(&[
        ("Main.arem", "open Facade\nlet answer = value"),
        ("Facade.arem", facade),
        ("Library.arem", library),
    ])
    .check()
    .unwrap();
    // A private later binding is not public, so it removes the name from
    // the facade's re-export surface.
    for facade in [
        "open public Library (value)\nlet value = 99",
        "open public Library (value, other)\nlet other = 99",
    ] {
        let missing = if facade.contains("let other") {
            "other"
        } else {
            "value"
        };
        let error = Fixture::new(&[
            ("Main.arem", &format!("open Facade ({missing})")),
            ("Facade.arem", facade),
            ("Library.arem", library),
        ])
        .check()
        .unwrap_err();
        assert!(
            error
                .to_string()
                .contains(&format!("exports no name `{missing}`")),
            "{facade}\n{error}"
        );
    }
    // unopen only hides names locally; the re-export surface is untouched.
    let facade = "open public Library\nunopen Library";
    Fixture::new(&[
        ("Main.arem", "open Facade (value, other)"),
        ("Facade.arem", facade),
        ("Library.arem", library),
    ])
    .check()
    .unwrap();
    // The facade may still use the re-exported names while unopened, via
    // their qualified paths.
    let facade = "open public Library\nunopen Library\nlet kept = Library.value";
    Fixture::new(&[
        ("Main.arem", "open Facade (value, other)"),
        ("Facade.arem", facade),
        ("Library.arem", library),
    ])
    .check()
    .unwrap();
}

#[test]
fn public_open_does_not_weaken_cycle_detection() {
    let error = Fixture::new(&[
        ("Main.arem", "open A"),
        ("A.arem", "open public B"),
        ("B.arem", "open public A"),
    ])
    .check()
    .unwrap_err();
    assert!(
        error.to_string().contains("cyclic module import"),
        "{error}"
    );
}
