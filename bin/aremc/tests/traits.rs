use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
mod support;

use aremc::{infer, parser, syntax::Item};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn types(source: &str) -> Vec<String> {
    aremc::check(source)
        .unwrap()
        .bindings
        .iter()
        .map(|binding| binding.ty.to_string())
        .collect()
}

fn rejects(source: &str, message: &str) {
    let error = aremc::check(source).unwrap_err();
    assert!(error.message.contains(message), "{source}\n{error}");
}

struct Fixture {
    root: PathBuf,
    files: BTreeSet<PathBuf>,
}

impl Fixture {
    fn new(source: &str) -> Self {
        let parent =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/aremc-trait-tests");
        fs::create_dir_all(&parent).unwrap();
        let root = parent.join(format!(
            "{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let mut fixture = Self {
            root,
            files: BTreeSet::new(),
        };
        fixture.write("Main.arem", source);
        fixture
    }
    fn write(&mut self, name: &str, text: &str) {
        let path = self.root.join(name);
        fs::write(&path, support::hosted_source(text).as_bytes()).unwrap();
        self.files.insert(path);
    }
    fn check(&self) -> Result<aremc::project::CheckedProject, aremc::project::ProjectError> {
        aremc::project::check_file(&self.root.join("Main.arem"), None)
    }
    fn stdout(&mut self, expected: &str) {
        let checked = self.check().unwrap();
        let code = aremc::executable::emit_rust_bin(&checked).unwrap();
        assert_eq!(code, aremc::executable::emit_rust_bin(&checked).unwrap());
        self.write("generated.rs", &code);
        let program = self.root.join("program");
        self.files.insert(program.clone());
        let output = Command::new("rustc")
            .args(["--edition=2024", "-Dwarnings", "-C", "overflow-checks=off"])
            .arg(self.root.join("generated.rs"))
            .arg("-o")
            .arg(&program)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}\n{code}",
            String::from_utf8_lossy(&output.stderr)
        );
        let output = Command::new(program).output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(String::from_utf8(output.stdout).unwrap(), expected);
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        for path in &self.files {
            let _ = fs::remove_file(path);
        }
        let _ = fs::remove_dir(&self.root);
    }
}

#[test]
fn parser_preserves_multiple_associated_types_and_their_spans() {
    let source = "(* λ *) pub trait Convert { type Output; let convert : Self -> Output; type Wrapped<'a> }\nimpl Convert for I32 { type Output = Bool; let convert x = x > 0; type Wrapped<'a> = 'a }";
    let module = parser::parse(source).unwrap();
    let Item::Trait(declaration) = &module.items[0] else {
        panic!()
    };
    assert!(declaration.public);
    assert_eq!(declaration.associated.len(), 2);
    assert_eq!(declaration.associated[0].name, "Output");
    assert_eq!(declaration.associated[1].parameters, ["a"]);
    let span = declaration.associated[1].span;
    assert_eq!(&source[span.start..span.end], "type Wrapped<'a>");
    let Item::Impl(implementation) = &module.items[1] else {
        panic!()
    };
    let span = implementation.associated[1].span;
    assert_eq!(&source[span.start..span.end], "type Wrapped<'a> = 'a");
    infer::check(&module).unwrap();
}

#[test]
fn concrete_dispatch_checks_self_and_associated_results() {
    assert_eq!(
        types(
            "open Alloc.String (from)\ntrait Combine { type Output; let combine : Self -> Self -> Output }\nimpl Combine for I32 { type Output = I32; let combine x y = x + y }\nimpl Combine for String { type Output = String; let combine x y = y }\nlet number = Combine.combine 20i32 22\nlet text = Combine.combine (String.from \"left\") (String.from \"right\")"
        ),
        ["I32", "String"]
    );
}

#[test]
fn traits_without_associated_types_and_result_directed_self_are_supported() {
    assert_eq!(
        types(
            "trait Step { let step : Self -> Self; let zero : Unit -> Self }\nimpl Step for U8 { let step x = x + 1; let zero _ = 0 }\nlet next = Step.step 41u8\nlet zero : U8 = Step.zero ()"
        ),
        ["U8", "U8"]
    );
    Fixture::new("open Alloc.String (from)\nopen Core.IO\ntrait Step { let step : Self -> Self }\nimpl Step for U8 { let step x = x + 1 }\nlet main = if Step.step 255u8 = 0u8 then print_line (String.from \"native u8\") else pure ()").stdout("native u8\n");
}

#[test]
fn self_annotations_and_associated_alias_dependencies_do_not_escape_scope() {
    assert_eq!(
        types(
            "trait Convert { type Output; type Other; let convert : Self -> Output }\nimpl Convert for I32 { type Output = Other; type Other = Bool; let convert (x : Self) : Output = x > 0 }\nlet answer = Convert.convert 42i32"
        ),
        ["Bool"]
    );
    rejects(
        "trait T { type Output; let get : Self -> Output }\nlet bad (x : Output) = x",
        "unknown type `Output`",
    );
    rejects(
        "trait T { let get : Self -> Self }\nlet bad (x : Self) = x",
        "unknown type `Self`",
    );
}

#[test]
fn generic_associated_types_and_universal_method_variables_execute() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nopen Core.Option\ntrait Wrap { type Wrapped<'a>; let wrap : Self -> 'a -> Wrapped<'a> }\nimpl Wrap for Bool { type Wrapped<'a> = Option<'a>; let wrap _ value = Some value }\nlet first = Wrap.wrap true 42u8\nlet second = Wrap.wrap false (String.from \"generic\")\nlet main = match first with | Some value -> if value = 42u8 then (match second with | Some text -> print_line text | None -> pure ()) else pure () | None -> pure ()").stdout("generic\n");
}

#[test]
fn nongeneric_source_types_can_implement_static_traits() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\ntype Tag = Tag of I32\ntrait Describe { type Output; let describe : Self -> Output }\nimpl Describe for Tag { type Output = String; let describe value = match value with | Tag _ -> (String.from \"tag\") }\nlet main = print_line (Describe.describe (Tag 1i32))").stdout("tag\n");
}

#[test]
fn multi_parameter_associated_types_can_expand_to_native_functions() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\ntrait Map { type Mapped<'a, 'b>; let map : Self -> 'a -> 'b -> Mapped<'a, 'b> }\nimpl Map for Bool { type Mapped<'a, 'b> = FnOnce<'a, 'b>; let map _ first second = fun once ignored -> second }\nlet main = print_line (Map.map true 1u8 (String.from \"mapped\") 2u8)").stdout("mapped\n");
}

#[test]
fn partial_applications_and_higher_order_trait_methods_execute() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\ntrait Combine { type Output; let combine : Self -> Self -> Output }\nimpl Combine for I32 { type Output = I32; let combine x y = x + y }\nlet apply f x = f x\nlet main = let add : I32 -> I32 = Combine.combine 20i32 in if apply add 22 = 42 then print_line (String.from \"partial\") else pure ()").stdout("partial\n");
}

#[test]
fn associated_projections_can_resolve_other_pending_calls() {
    assert_eq!(
        types(
            "trait Convert { type Output; let convert : Self -> Output }\nimpl Convert for I32 { type Output = Bool; let convert x = x > 0 }\ntrait Flip { let flip : Self -> Self }\nimpl Flip for Bool { let flip x = not x }\nlet answer = Flip.flip (Convert.convert 1i32)"
        ),
        ["Bool"]
    );
}

#[test]
fn generic_dispatch_infers_constraints_instead_of_guessing_one_implementation() {
    let prefix =
        "trait Step { let step : Self -> Self }\nimpl Step for I32 { let step x = x + 1 }\n";
    let checked = aremc::check(&format!("{prefix}let generic x = Step.step x")).unwrap();
    assert_eq!(checked.bindings[0].ty.to_string(), "'a -> 'a");
    assert_eq!(checked.bindings[0].predicates.len(), 1);
    rejects(
        &format!("{prefix}let bad = Step.step true"),
        "no implementation",
    );
    rejects(
        &format!("{prefix}let bad = Step.missing 1i32"),
        "has no method",
    );
    rejects(
        &format!("{prefix}let bad = Step.step (fun x -> x)"),
        "requires a named Self type",
    );
    // Numeric literals retain the existing defaulting rule, not unique-instance guessing.
    assert_eq!(types(&format!("{prefix}let good = Step.step 1")), ["I32"]);
}

#[test]
fn implementation_bodies_receive_concrete_signature_context() {
    assert_eq!(
        types(
            "trait Inner { let inner : Self -> Self }\nimpl Inner for U8 { let inner x = x + 1 }\ntrait Outer { let outer : Self -> Self }\nimpl Outer for U8 { let outer x = Inner.inner x }\nlet answer = Outer.outer 41u8"
        ),
        ["U8"]
    );
}

#[test]
fn implementation_shapes_and_universality_are_checked() {
    for (source, message) in [
        ("trait T { type Output; type Output }", "duplicate"),
        ("trait T { type Self }", "reserved"),
        ("trait T { let value : Self }", "function signatures"),
        (
            "trait T { let f : Self -> Self; let f : Self -> Self }",
            "duplicate trait method",
        ),
        (
            "trait T { type Output }\nimpl T for I32 {}",
            "missing trait implementation associated types",
        ),
        (
            "trait T {}\nimpl T for I32 { type Unknown = I32 }",
            "does not match",
        ),
        (
            "trait T { type Output }\nimpl T for I32 { type Output = I32; type Output = I32 }",
            "duplicate implementation associated type",
        ),
        (
            "trait T { type Output<'a> }\nimpl T for I32 { type Output = I32 }",
            "parameter arity",
        ),
        (
            "trait T { type Output }\nimpl T for I32 { type Output = 'a }",
            "undeclared type variable",
        ),
        (
            "trait T { let f : Self -> Self }\nimpl T for I32 {}",
            "missing trait implementation methods",
        ),
        (
            "trait T {}\nimpl T for I32 { let extra x = x }",
            "not declared",
        ),
        (
            "trait T { let f : Self -> Self }\nimpl T for I32 { let f x = x; let f x = x }",
            "duplicate implementation method",
        ),
        (
            "trait T { let f : Self -> Bool }\nimpl T for I32 { let f x = x + 1 }",
            "type mismatch",
        ),
        (
            "trait T { let identity : Self -> 'a -> 'a }\nimpl T for I32 { let identity _ value = 1i32 }",
            "type mismatch",
        ),
    ] {
        rejects(source, message);
    }
}

#[test]
fn trait_example_and_recursive_implementation_methods_execute() {
    Fixture::new(include_str!("../../../examples/Traits.arem")).stdout("Static traits work\n");
    Fixture::new("open Alloc.String (from)\nopen Core.IO\ntrait Count { let count : Self -> Self }\nimpl Count for I32 { let rec count n = if n = 0 then 0 else count (n - 1) + 1 }\nlet main = if Count.count 4i32 = 4 then print_line (String.from \"recursive\") else pure ()").stdout("recursive\n");
}

#[test]
fn marker_traits_and_self_associated_aliases_check_without_leaking_methods() {
    assert_eq!(
        types(
            "trait Marker {}\nimpl Marker for Bool {}\ntrait Identity { type Output; let identity : Self -> Output }\nimpl Identity for I32 { type Output = Self; let identity x = x }\nlet answer = Identity.identity 42i32"
        ),
        ["I32"]
    );
    rejects(
        "trait T { let get : Self -> Self }\nimpl T for I32 { let get x = x }\nlet bad = get 1i32",
        "unbound value `get`",
    );
}

#[test]
fn associated_cycles_and_generic_implementation_targets_are_diagnosed() {
    for source in [
        "trait T { type Output }\nimpl T for I32 { type Output = Output }",
        "trait T { type A; type B }\nimpl T for I32 { type A = B; type B = A }",
    ] {
        rejects(source, "cyclic associated type");
    }
    rejects(
        "type Box<'a> = Box of 'a\ntrait T {}\nimpl<'a> T for Box<'a> {}",
        "generic ordinary trait implementations",
    );
    rejects(
        "type Box<'a> = Box of 'a\ntrait T {}\nimpl T for Box<I32> {}",
        "specialized generic ordinary trait implementations",
    );
}

#[test]
fn public_traits_and_associated_outputs_cannot_leak_private_types() {
    rejects(
        "type Hidden = Hidden\npub trait T { let get : Self -> Hidden }",
        "public interface exposes private type",
    );
    rejects(
        "type Hidden = Hidden\npub trait T { type Output; let get : Self -> Output }\nimpl T for I32 { type Output = Hidden; let get _ = Hidden }",
        "public interface exposes private type",
    );
    rejects(
        "type Hidden = Hidden\ntrait T { type Output; let get : Self -> Output }\nimpl T for I32 { type Output = Hidden; let get _ = Hidden }\npub let leak x = T.get (x : I32)",
        "public interface exposes private type",
    );
}

#[test]
fn imported_traits_can_be_implemented_without_locality_restrictions() {
    let mut fixture = Fixture::new(
        "open Core.IO\nopen Traits (Display)\nopen Implementation\nlet main = print_line (Display.display 1i32)",
    );
    fixture.write(
        "Traits.arem",
        "pub trait Display { let display : Self -> String }",
    );
    fixture.write(
        "Implementation.arem",
        "open Alloc.String (from)\nopen Traits (Display)\nimpl Display for I32 { let display _ = (String.from \"imported trait\") }",
    );
    fixture.stdout("imported trait\n");
}

#[test]
fn selective_trait_scope_and_qualified_access_are_enforced() {
    let mut fixture = Fixture::new(
        "open Alloc.String (from)\nopen Traits (other)\nimpl Display for I32 { let display _ = (String.from \"bad\") }",
    );
    fixture.write(
        "Traits.arem",
        "pub trait Display { let display : Self -> String }\npub let other x = x",
    );
    assert!(
        fixture
            .check()
            .unwrap_err()
            .diagnostic
            .message
            .contains("unknown trait `Display`")
    );
    fixture.write("Main.arem", "open Alloc.String (from)\nopen Traits (Display)\nunopen Traits (Display)\nimpl Display for I32 { let display _ = (String.from \"bad\") }");
    assert!(
        fixture
            .check()
            .unwrap_err()
            .diagnostic
            .message
            .contains("unknown trait `Display`")
    );
    fixture.write("Main.arem", "open Alloc.String (from)\nopen Core.IO\nopen Traits (Display)\nunopen Traits (Display)\nimpl Traits.Display for I32 { let display _ = (String.from \"qualified\") }\nlet main = print_line (Traits.Display.display 1i32)");
    fixture.stdout("qualified\n");
}

#[test]
fn duplicate_instances_across_modules_are_rejected_at_the_second_implementation() {
    let mut fixture = Fixture::new("open A\nopen B");
    fixture.write("Traits.arem", "pub trait T { let get : Self -> Self }");
    for name in ["A.arem", "B.arem"] {
        fixture.write(
            name,
            "open Traits (T)\nimpl T for I32 { let get value = value }",
        );
    }
    let error = fixture.check().unwrap_err();
    assert!(error.path.ends_with("B.arem"));
    assert!(
        error
            .diagnostic
            .message
            .contains("overlapping implementation")
    );
}

#[test]
fn imported_trait_methods_retain_private_captures_in_reusable_closures() {
    let mut fixture = Fixture::new(
        "open Core.IO\nopen Traits (Display)\nopen Implementation\nlet make (x : I32) = fun (_ : Unit) -> Display.display x\nlet main = let f = make 1 in let* _ = print_line (f ()) in print_line (f ())",
    );
    fixture.write(
        "Traits.arem",
        "pub trait Display { let display : Self -> String }",
    );
    fixture.write("Implementation.arem", "open Alloc.String (from)\nopen Traits (Display)\nopen Core.Clone\nlet text = (String.from \"captured\")\nimpl Display for I32 { let display _ = clone &text }");
    fixture.stdout("captured\ncaptured\n");
}

#[test]
fn trait_methods_construct_fresh_io_actions_without_running_them() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\ntrait Announce { type Action; let announce : Self -> Action }\nimpl Announce for String { type Action = IO<Unit>; let announce text = print_line text }\nlet unused = Announce.announce (String.from \"unused\")\nlet action (_ : Unit) = Announce.announce (String.from \"used\")\nlet main = let* _ = action () in action ()").stdout("used\nused\n");
}

#[test]
fn trait_shadowing_does_not_retarget_earlier_function_bodies() {
    let mut fixture = Fixture::new(
        "open Core.IO\nopen A\nlet earlier (x : I32) = Render.render x\nopen B\nlet later (x : I32) = Render.render x\nlet main = let* _ = print_line (earlier 1) in print_line (later 1)",
    );
    for name in ["A", "B"] {
        fixture.write(&format!("{name}.arem"), &format!("pub trait Render {{ let render : Self -> Str }}\nimpl Render for I32 {{ let render _ = \"{name}\" }}"));
    }
    fixture.stdout("A\nB\n");
}
