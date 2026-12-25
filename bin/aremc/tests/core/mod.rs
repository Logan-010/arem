//! Bundled Core and prelude resolution tests.

use super::*;

#[test]
fn bundled_core_modules_load_without_a_local_standard_library() {
    let fixture = Fixture::new(&[(
        "Main.arem",
        "open Core.Bool\nopen Core.Cmp\nopen Core.Num\nlet value = min (abs (-7)) 10\nlet flag = not false\nlet sign = signum (-5)",
    )]);
    let checked = fixture.check().unwrap();
    assert_eq!(types(&checked), ["I32", "Bool", "I32"]);
    assert_eq!(source_module_count(&checked), 1);
    assert!(!fixture.path("Core").exists());
    assert!(
        checked
            .project
            .modules
            .contains_key(Path::new("Core/Cmp.arem"))
    );
}

#[test]
fn explicit_core_prelude_exports_its_forwarding_bindings() {
    let fixture = Fixture::new(&[(
        "Main.arem",
        "open Core.Prelude\nlet f x = min (max x 0) 100\nlet b = Core.Prelude.not false\nlet s = signum (-10)",
    )]);
    assert_eq!(
        types(&fixture.check().unwrap()),
        ["I32 -> I32", "Bool", "I32"]
    );
}

#[test]
fn core_root_is_empty_and_leading_unopen_disables_default_prelude() {
    let root = Fixture::new(&[("Main.arem", "open Core")]);
    assert!(root.check().unwrap().entry().bindings.is_empty());
    for source in [
        "unopen Core.Prelude\nlet x = min 1 2",
        "unopen Core.Prelude\nopen Core\nlet x = min 1 2",
    ] {
        let fixture = Fixture::new(&[("Main.arem", source)]);
        assert!(
            fixture
                .check()
                .unwrap_err()
                .diagnostic
                .message
                .contains("unbound value `min`")
        );
    }
}

#[test]
fn project_files_cannot_shadow_the_reserved_core_namespace() {
    let fixture = Fixture::new(&[
        ("Main.arem", "open Core.Cmp\nlet x = Core.Cmp.min 1 2"),
        ("Core/Cmp.arem", "invalid project file must not be parsed"),
        ("Core.arem", "invalid project root must not be parsed"),
    ]);
    let checked = fixture.check().unwrap();
    assert_eq!(types(&checked), ["I32"]);
    assert_eq!(source_module_count(&checked), 1);
    assert!(
        !checked
            .project
            .modules
            .contains_key(&fs::canonicalize(fixture.path("Core/Cmp.arem")).unwrap())
    );
}

#[test]
fn unknown_core_modules_never_fall_back_to_project_files() {
    let fixture = Fixture::new(&[
        ("Main.arem", "open Core.Missing"),
        ("Core/Missing.arem", "let value = 1"),
    ]);
    let error = fixture.check().unwrap_err();
    assert!(error.path.ends_with("Main.arem"));
    assert_eq!(
        error.diagnostic.message,
        "unknown Core module `Core.Missing`"
    );
    assert!(error.to_string().contains("Main.arem:1:1:"));
}

#[test]
fn core_imports_are_independent_of_the_project_source_root_override() {
    let fixture = Fixture::new(&[
        ("Main.arem", "open Core.Cmp\nlet x = min 1 2"),
        ("lib/Unused.arem", "this file is not reached"),
    ]);
    let checked = check_file(&fixture.path("Main.arem"), Some(&fixture.path("lib"))).unwrap();
    assert_eq!(types(&checked), ["I32"]);
}

#[test]
fn core_call_type_errors_point_to_the_client_not_the_standard_library() {
    let fixture = Fixture::new(&[("Main.arem", "open Core.Cmp\nlet bad = min true 1")]);
    let error = fixture.check().unwrap_err();
    assert!(error.path.ends_with("Main.arem"));
    assert!(error.diagnostic.message.contains("type mismatch"));
}

#[test]
fn every_registered_core_module_is_unique_and_checks_through_the_normal_pipeline() {
    let mut paths = BTreeSet::new();
    let mut names = BTreeSet::new();
    for module in aremc::stdlib::CORE_MODULES {
        assert!(paths.insert(module.path));
        assert!(names.insert(module.name.join(".")));
        for component in module.name {
            assert!(
                component
                    .chars()
                    .next()
                    .is_some_and(|ch| ch.is_ascii_uppercase())
            );
        }
        assert_eq!(
            Path::new(module.path)
                .file_stem()
                .unwrap()
                .to_str()
                .unwrap(),
            *module.name.last().unwrap()
        );
        let source = format!("open {}", module.name.join("."));
        let fixture = Fixture::new(&[("Main.arem", &source)]);
        let checked = fixture.check().unwrap();
        assert_eq!(
            checked.project.modules[Path::new(module.path)].source,
            module.source
        );
    }
}

#[test]
fn only_exact_pascal_case_core_is_reserved() {
    let fixture = Fixture::new(&[
        ("Main.arem", "open core\nlet x = value"),
        ("core.arem", "pub let value = 1"),
    ]);
    assert_eq!(types(&fixture.check().unwrap()), ["I32"]);
    let fixture = Fixture::new(&[("Main.arem", "open Core.cmp")]);
    assert!(
        fixture
            .check()
            .unwrap_err()
            .diagnostic
            .message
            .contains("unknown Core module")
    );
}

#[test]
fn renaming_arem_core_does_not_rewrite_rusts_core_crate_name() {
    let fixture = Fixture::new(&[("Main.arem", "open rust core.fmt")]);
    assert_eq!(
        load(&fixture.path("Main.arem"), None)
            .unwrap()
            .modules
            .len(),
        10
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

#[test]
fn default_prelude_is_opened_once_and_is_not_reexported() {
    let fixture = Fixture::new(&[
        (
            "Main.arem",
            "open Helper\nlet answer = bound (abs (-20))\nlet qualified = Core.Prelude.min 1 2",
        ),
        ("Helper.arem", "pub let bound value = min value 10"),
    ]);
    let checked = fixture.check().unwrap();
    assert_eq!(types(&checked), ["I32", "I32"]);
    assert_eq!(
        checked
            .project
            .order
            .iter()
            .filter(|path| path.as_path() == Path::new("Core/Prelude.arem"))
            .count(),
        1
    );
    let fixture = Fixture::new(&[
        (
            "Main.arem",
            "unopen Core.Prelude\nopen Helper\nlet answer = Helper.min 1 2",
        ),
        ("Helper.arem", "pub let bound value = min value 10"),
    ]);
    assert!(
        fixture
            .check()
            .unwrap_err()
            .diagnostic
            .message
            .contains("unbound value `Helper.min`")
    );
}

#[test]
fn prelude_opt_out_is_per_module_and_explicit_open_can_restore_it() {
    let fixture = Fixture::new(&[
        (
            "Main.arem",
            "unopen Core.Prelude\nopen Helper\nlet answer = bound 20",
        ),
        ("Helper.arem", "pub let bound value = min value 10"),
    ]);
    let checked = fixture.check().unwrap();
    assert_eq!(types(&checked), ["I32"]);
    assert!(
        !checked.project.modules[&checked.project.entry]
            .dependencies
            .contains_key(&vec!["Core".into(), "Prelude".into()])
    );
    let fixture = Fixture::new(&[
        (
            "Main.arem",
            "unopen Core.Prelude\nopen Helper\nlet answer = min 1 2",
        ),
        ("Helper.arem", "pub let bound value = min value 10"),
    ]);
    assert!(
        fixture
            .check()
            .unwrap_err()
            .diagnostic
            .message
            .contains("unbound value `min`")
    );
    let fixture = Fixture::new(&[(
        "Main.arem",
        "unopen Core.Prelude\nopen Core.Prelude\nlet answer = min 1 2",
    )]);
    assert_eq!(types(&fixture.check().unwrap()), ["I32"]);
    let fixture = Fixture::new(&[(
        "Main.arem",
        "let before = min 1 2\nlet min flag = flag && true\nlet after = min true\nlet original = Core.Prelude.min 1 2",
    )]);
    assert_eq!(
        types(&fixture.check().unwrap()),
        ["I32", "Bool -> Bool", "Bool", "I32"]
    );
}
