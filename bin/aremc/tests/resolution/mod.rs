//! Import resolution, shadowing, and failure tests.

use super::*;

#[test]
fn bundled_test_is_available_without_a_local_library() {
    let fixture = Fixture::new(&[
        ("Main.arem", "open Test\nlet answer = 42"),
        ("Test.arem", "invalid project file must not be parsed"),
    ]);
    let checked = fixture.check().unwrap();
    assert_eq!(types(&checked), ["I32"]);
    assert!(
        checked
            .project
            .modules
            .contains_key(Path::new("Test/Test.arem"))
    );
}

#[test]
fn bundled_std_is_reserved_and_does_not_leak_hosted_names_into_core() {
    let fixture = Fixture::new(&[
        (
            "Main.arem",
            "open Alloc.String (from)\nopen Std.IO\nlet output = print_line (String.from \"hosted\")",
        ),
        ("Std/IO.arem", "this is not valid Arem"),
    ]);
    let checked = fixture.check().unwrap();
    assert!(
        checked
            .project
            .modules
            .contains_key(&PathBuf::from("Std/IO.arem"))
    );
    for source in [
        "open Alloc.String (from)\nopen Core.IO\nlet output = print_line (String.from \"not portable\")",
        "open Core.IO\nlet error (value : IoError) = value",
    ] {
        assert!(aremc::check(source).is_err());
    }
    let fixture = Fixture::new(&[
        ("Main.arem", "open Std.Unknown"),
        ("Std/Unknown.arem", "pub let value = true"),
    ]);
    assert!(
        fixture
            .check()
            .unwrap_err()
            .diagnostic
            .message
            .contains("unknown Std module")
    );
    for module in aremc::stdlib::STD_MODULES {
        let name = module
            .name
            .iter()
            .map(|part| (*part).to_owned())
            .collect::<Vec<_>>();
        let checked = aremc::project::check_bundled(&name).unwrap();
        assert_eq!(checked.project.entry, PathBuf::from(module.path));
        assert!(aremc::project::check_core(&name).is_err());
    }
}

#[test]
fn imports_values_and_full_qualified_names() {
    let fixture = Fixture::new(&[
        (
            "Main.arem",
            "open Math\nlet answer = square 3 + Math.add 1 2",
        ),
        (
            "Math.arem",
            "pub let add x y = x + y\npub let square x = x * x",
        ),
    ]);
    let checked = fixture.check().unwrap();
    assert_eq!(types(&checked), ["I32"]);
    assert_eq!(source_module_count(&checked), 2);
    assert_eq!(checked.project.order.last(), Some(&checked.project.entry));
}

#[test]
fn child_imports_use_directory_paths_without_loading_parent_files() {
    let fixture = Fixture::new(&[
        (
            "Main.arem",
            "open Module.Sub\nlet x = value\nlet y = Module.Sub.value",
        ),
        ("Module/Sub.arem", "pub let value = true"),
        ("Module.arem", "This parent should never be parsed"),
    ]);
    let checked = fixture.check().unwrap();
    assert_eq!(types(&checked), ["Bool", "Bool"]);
    assert_eq!(source_module_count(&checked), 2);
    assert!(
        !checked
            .project
            .modules
            .contains_key(&fs::canonicalize(fixture.path("Module.arem")).unwrap())
    );
}

#[test]
fn nested_imports_resolve_from_the_fixed_source_root() {
    let fixture = Fixture::new(&[
        ("Main.arem", "open Module.Sub\nlet result = value"),
        (
            "Module/Sub.arem",
            "open Shared\npub let value = Shared.value",
        ),
        ("Shared.arem", "pub let value = 1"),
        ("Module/Shared.arem", "let value = true"),
        ("Unused.arem", "this is not valid syntax"),
    ]);
    let checked = fixture.check().unwrap();
    assert_eq!(types(&checked), ["I32"]);
    assert_eq!(source_module_count(&checked), 3);
}

#[test]
fn imported_polymorphism_and_module_type_variables_stay_independent() {
    let fixture = Fixture::new(&[
        (
            "Main.arem",
            "open Alloc.String (from)\nopen Identity\nopen Keep\nlet n = id 1\nlet b = Identity.id true\nlet value = keep (String.from \"text\") false",
        ),
        ("Identity.arem", "pub let id x = x"),
        ("Keep.arem", "pub let keep x y = x"),
    ]);
    assert_eq!(types(&fixture.check().unwrap()), ["I32", "Bool", "String"]);
}

#[test]
fn diamond_imports_are_loaded_once_in_deterministic_dependency_order() {
    let fixture = Fixture::new(&[
        (
            "Main.arem",
            "open Left\nopen Right\nlet n = number\nlet b = boolean",
        ),
        ("Left.arem", "open Shared\npub let number = id 1"),
        ("Right.arem", "open Shared\npub let boolean = id true"),
        ("Shared.arem", "pub let id x = x"),
    ]);
    let checked = fixture.check().unwrap();
    assert_eq!(types(&checked), ["I32", "Bool"]);
    let names: Vec<_> = checked
        .project
        .order
        .iter()
        .map(|path| path.file_name().unwrap().to_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "Bool.arem",
            "Ord.arem",
            "Cmp.arem",
            "PartialOrd.arem",
            "Ops.arem",
            "Num.arem",
            "Monad.arem",
            "IO.arem",
            "Prelude.arem",
            "Shared.arem",
            "Left.arem",
            "Right.arem",
            "Main.arem"
        ]
    );
    assert_eq!(
        checked.project.order,
        fixture.check().unwrap().project.order
    );
}

#[test]
fn imports_and_local_bindings_shadow_in_source_order() {
    let fixture = Fixture::new(&[
        (
            "Main.arem",
            "open Alloc.String (from)\nopen First\nlet before = value\nopen Second\nlet flag = value\nlet original = First.value\nlet value = (String.from \"local\")\nlet text = value\nopen First\nlet restored = value",
        ),
        ("First.arem", "pub let value = 1"),
        ("Second.arem", "pub let value = true"),
    ]);
    assert_eq!(
        types(&fixture.check().unwrap()),
        ["I32", "Bool", "I32", "String", "String", "I32"]
    );
}

#[test]
fn imports_are_not_in_scope_before_their_open_declaration() {
    let fixture = Fixture::new(&[
        ("Main.arem", "let bad = value\nopen Other"),
        ("Other.arem", "pub let value = 1"),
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
fn imports_do_not_implicitly_reexport_other_modules() {
    let fixture = Fixture::new(&[
        ("Main.arem", "open Outer\nlet bad = Outer.hidden"),
        ("Outer.arem", "open Inner\npub let own = hidden"),
        ("Inner.arem", "pub let hidden = 1"),
    ]);
    assert!(
        fixture
            .check()
            .unwrap_err()
            .diagnostic
            .message
            .contains("unbound value `Outer.hidden`")
    );
}

#[test]
fn dependency_scopes_do_not_inherit_values_from_the_importer() {
    let fixture = Fixture::new(&[
        ("Main.arem", "let private_value = 1\nopen Dependency"),
        ("Dependency.arem", "let bad = private_value"),
    ]);
    let error = fixture.check().unwrap_err();
    assert!(error.path.ends_with("Dependency.arem"));
    assert!(
        error
            .diagnostic
            .message
            .contains("unbound value `private_value`")
    );
}

#[test]
fn final_own_bindings_are_exported_even_if_a_later_open_shadows_them() {
    let fixture = Fixture::new(&[
        (
            "Main.arem",
            "open Outer\nlet result = value\nlet from_inner = Outer.from_inner",
        ),
        (
            "Outer.arem",
            "pub let value = false\npub let value = 1\nopen Inner\npub let from_inner = value",
        ),
        ("Inner.arem", "pub let value = true"),
    ]);
    assert_eq!(types(&fixture.check().unwrap()), ["I32", "Bool"]);
}

#[test]
fn missing_imports_point_to_the_importer_and_exact_requested_path() {
    let fixture = Fixture::new(&[("Main.arem", "-- header\nopen Missing.Child")]);
    let error = fixture.check().unwrap_err();
    assert!(error.path.ends_with("Main.arem"));
    assert!(error.diagnostic.message.contains("Missing/Child.arem"));
    let source = error.source.as_ref().unwrap();
    assert_eq!(
        &source[error.diagnostic.span.start..error.diagnostic.span.end],
        "open Missing.Child"
    );
    assert!(error.to_string().contains("Main.arem:2:1:"));
}

#[test]
fn detects_direct_and_indirect_cycles_at_the_closing_import() {
    let direct = Fixture::new(&[("Main.arem", "open Main")]);
    assert!(
        direct
            .check()
            .unwrap_err()
            .diagnostic
            .message
            .contains("Main.arem -> Main.arem")
    );
    let indirect = Fixture::new(&[
        ("Main.arem", "open A"),
        ("A.arem", "open B"),
        ("B.arem", "open A"),
    ]);
    let error = indirect.check().unwrap_err();
    assert!(error.path.ends_with("B.arem"));
    assert!(
        error
            .diagnostic
            .message
            .contains("Main.arem -> A.arem -> B.arem -> A.arem")
    );
}

#[test]
fn imported_syntax_and_type_errors_keep_their_own_file_and_source() {
    for source in ["let x =", "let x = true + 1"] {
        let fixture = Fixture::new(&[("Main.arem", "open Broken"), ("Broken.arem", source)]);
        let error = fixture.check().unwrap_err();
        assert!(error.path.ends_with("Broken.arem"));
        assert_eq!(error.source.as_deref(), Some(source));
        assert!(error.to_string().contains("Broken.arem:1:"));
    }
}

#[test]
fn imported_function_argument_errors_point_to_the_call_site() {
    let fixture = Fixture::new(&[
        ("Main.arem", "open Math\nlet bad = increment true"),
        ("Math.arem", "pub let increment x = x + 1"),
    ]);
    let error = fixture.check().unwrap_err();
    assert!(error.path.ends_with("Main.arem"));
    assert!(error.diagnostic.message.contains("type mismatch"));
}

#[test]
fn source_root_can_be_overridden_independently_of_the_entry_directory() {
    let fixture = Fixture::new(&[
        ("app/Main.arem", "open Shared\nlet value = Shared.value"),
        ("lib/Shared.arem", "pub let value = 1"),
    ]);
    let checked = check_file(&fixture.path("app/Main.arem"), Some(&fixture.path("lib"))).unwrap();
    assert_eq!(types(&checked), ["I32"]);
    assert_eq!(
        checked.project.source_root,
        fs::canonicalize(fixture.path("lib")).unwrap()
    );
    assert!(check_file(&fixture.path("app/Main.arem"), None).is_err());
}

#[test]
fn only_the_entry_modules_own_main_is_an_entry_point() {
    let fixture = Fixture::new(&[
        ("Main.arem", "open Helpers\nlet result = Helpers.main 1"),
        ("Helpers.arem", "pub let main x = x + 1"),
    ]);
    assert_eq!(types(&fixture.check().unwrap()), ["I32"]);
}

#[test]
fn root_entry_and_read_failures_are_diagnostics_not_panics() {
    let fixture = Fixture::new(&[("Main.arem", "let x = 1")]);
    assert!(
        load(&fixture.path("Missing.arem"), None)
            .unwrap_err()
            .source
            .is_none()
    );
    assert!(
        load(&fixture.path("Main.txt"), None)
            .unwrap_err()
            .diagnostic
            .message
            .contains(".arem extension")
    );
    assert!(
        load(&fixture.path("Main.arem"), Some(&fixture.path("Missing")))
            .unwrap_err()
            .diagnostic
            .message
            .contains("source root")
    );
    assert!(
        load(&fixture.path("Main.arem"), Some(&fixture.path("Main.arem")))
            .unwrap_err()
            .diagnostic
            .message
            .contains("must be a directory")
    );
    fs::write(fixture.path("Main.arem"), [0xff, 0xfe]).unwrap();
    assert!(
        fixture
            .check()
            .unwrap_err()
            .diagnostic
            .message
            .contains("cannot read source")
    );
}

#[test]
fn rust_imports_do_not_load_arem_files_or_acquire_guessed_types() {
    let fixture = Fixture::new(&[("Main.arem", "open rust Rayon.Prelude")]);
    assert_eq!(
        load(&fixture.path("Main.arem"), None)
            .unwrap()
            .modules
            .keys()
            .filter(|path| path.is_absolute())
            .count(),
        1
    );
    assert!(
        fixture
            .check()
            .unwrap_err()
            .diagnostic
            .message
            .contains("Rust imports")
    );
}

#[cfg(unix)]
#[test]
fn aliases_to_the_same_file_are_loaded_once() {
    let mut fixture = Fixture::new(&[
        (
            "Main.arem",
            "open Original\nopen Alias\nlet n = Original.id 1\nlet b = Alias.id true",
        ),
        ("Original.arem", "pub let id x = x"),
    ]);
    fixture.symlink("Original.arem", "Alias.arem");
    let checked = fixture.check().unwrap();
    assert_eq!(types(&checked), ["I32", "Bool"]);
    assert_eq!(source_module_count(&checked), 2);
}

#[cfg(unix)]
#[test]
fn imported_symlinks_cannot_escape_the_source_root() {
    let mut fixture = Fixture::new(&[
        ("src/Main.arem", "open Outside"),
        ("Outside.arem", "let secret = 1"),
    ]);
    fixture.symlink("../Outside.arem", "src/Outside.arem");
    let error = check_file(&fixture.path("src/Main.arem"), None).unwrap_err();
    assert!(error.diagnostic.message.contains("outside the source root"));
    assert!(error.path.ends_with(Path::new("src/Main.arem")));
}
