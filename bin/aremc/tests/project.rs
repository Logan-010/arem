use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use aremc::project::{CheckedProject, ProjectError, check_file, load};

static NEXT_DIRECTORY: AtomicU64 = AtomicU64::new(0);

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

struct Fixture {
    root: PathBuf,
    files: Vec<PathBuf>,
    directories: BTreeSet<PathBuf>,
}

impl Fixture {
    fn new(files: &[(&str, &str)]) -> Self {
        let parent =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/aremc-project-tests");
        fs::create_dir_all(&parent).unwrap();
        let root = parent.join(format!(
            "{}-{}",
            std::process::id(),
            NEXT_DIRECTORY.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let mut fixture = Self {
            root,
            files: Vec::new(),
            directories: BTreeSet::new(),
        };
        for (name, source) in files {
            let path = fixture.path(name);
            let mut parent = path.parent().unwrap();
            while parent != fixture.root {
                fixture.directories.insert(parent.into());
                parent = parent.parent().unwrap();
            }
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, source).unwrap();
            fixture.files.push(path);
        }
        fixture
    }

    fn path(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    fn check(&self) -> Result<CheckedProject, ProjectError> {
        check_file(&self.path("Main.arem"), None)
    }

    #[cfg(unix)]
    fn symlink(&mut self, target: &str, name: &str) {
        let path = self.path(name);
        std::os::unix::fs::symlink(target, &path).unwrap();
        self.files.push(path);
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        for path in self.files.iter().rev() {
            let _ = fs::remove_file(path);
        }
        let mut directories: Vec<_> = self.directories.iter().collect();
        directories.sort_by_key(|path| std::cmp::Reverse(path.components().count()));
        for directory in directories {
            let _ = fs::remove_dir(directory);
        }
        let _ = fs::remove_dir(&self.root);
    }
}

fn types(checked: &CheckedProject) -> Vec<String> {
    checked
        .entry()
        .bindings
        .iter()
        .map(|binding| binding.ty.to_string())
        .collect()
}

fn source_module_count(checked: &CheckedProject) -> usize {
    checked
        .project
        .modules
        .keys()
        .filter(|path| path.is_absolute())
        .count()
}

#[test]
fn bundled_std_is_reserved_and_does_not_leak_hosted_names_into_core() {
    let fixture = Fixture::new(&[
        (
            "Main.arem",
            "open Std.IO\nlet output = print_line \"hosted\"",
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
        "open Core.IO\nlet output = print_line \"not portable\"",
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
            "open Identity\nopen Keep\nlet n = id 1\nlet b = Identity.id true\nlet value = keep \"text\" false",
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
            "open First\nlet before = value\nopen Second\nlet flag = value\nlet original = First.value\nlet value = \"local\"\nlet text = value\nopen First\nlet restored = value",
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
            ("Main.arem", "open Library\nlet action = copy \"text\""),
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
