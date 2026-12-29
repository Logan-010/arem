use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
mod support;

static NEXT: AtomicU64 = AtomicU64::new(0);

const STEP: &str = "trait Step { let step : Self -> Self }\nimpl Step for I32 { let step x = x + 1 }\nimpl Step for Bool { let step x = not x }\n";
const COMBINE: &str = "open Alloc.String (from)\ntrait Combine { type Output; let combine : Self -> Self -> Output }\nimpl Combine for I32 { type Output = Bool; let combine x y = x < y }\nimpl Combine for Bool { type Output = String; let combine x y = (String.from \"combined\") }\n";

fn check(source: &str) -> aremc::infer::CheckedModule {
    aremc::check(source).unwrap()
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
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/aremc-constraint-tests");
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
    fn write(&mut self, name: &str, source: &str) {
        let path = self.root.join(name);
        fs::write(&path, support::hosted_source(source).as_bytes()).unwrap();
        self.files.insert(path);
    }
    fn command(&self, arguments: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_aremc"))
            .current_dir(&self.root)
            .args(arguments)
            .output()
            .unwrap()
    }
    fn checked(&self) -> Result<aremc::project::CheckedProject, aremc::project::ProjectError> {
        aremc::project::check_file(&self.root.join("Main.arem"), None)
    }
    fn stdout(&mut self, expected: &str) {
        let checked = self.checked().unwrap();
        let code = aremc::executable::emit_rust_bin(&checked).unwrap();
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
fn inferred_predicates_generalize_and_instantiate_at_independent_types() {
    let checked = check(&format!(
        "{STEP}let twice x = Step.step (Step.step x)\nlet number = twice 1i32\nlet boolean = twice true"
    ));
    assert_eq!(
        checked.bindings[0].to_string(),
        "twice : 'a -> 'a where 'a: Standalone.Step"
    );
    assert_eq!(checked.bindings[0].predicates.len(), 1);
    assert_eq!(checked.bindings[1].ty.to_string(), "I32");
    assert_eq!(checked.bindings[2].ty.to_string(), "Bool");
    assert!(checked.bindings[1].predicates.is_empty());
    assert!(checked.bindings[2].predicates.is_empty());
}

#[test]
fn higher_order_and_local_aliases_preserve_obligations() {
    let checked = check(&format!(
        "{STEP}let apply f x = f x\nlet outer x = let local y = Step.step y in apply local x\nlet number = outer 1i32\nlet boolean = outer true"
    ));
    assert_eq!(checked.bindings[1].predicates.len(), 1);
    rejects(
        &format!(
            "{STEP}let apply f x = f x\nlet local x = let alias = Step.step in apply alias x\nlet wrong = local \"text\""
        ),
        "no implementation",
    );
}

#[test]
fn captured_and_unused_local_constraints_flow_to_the_outer_binding() {
    for body in [
        "let local _ = Step.step x in local ()",
        "let unused _ = Step.step x in x",
    ] {
        let checked = check(&format!(
            "{STEP}let outer x = {body}\nlet number = outer 1i32\nlet boolean = outer true"
        ));
        assert_eq!(checked.bindings[0].predicates.len(), 1);
        rejects(
            &format!("{STEP}let outer x = {body}\nlet wrong = outer \"text\""),
            "no implementation",
        );
    }
}

#[test]
fn explicit_complete_bounds_are_universal_and_scope_over_local_annotations() {
    let checked = check(&format!(
        "{STEP}let helper<'a: Step> (x : 'a) : 'a = let local (y : 'a) = Step.step y in local x\nlet number = helper 1i32\nlet boolean = helper true"
    ));
    assert_eq!(
        checked.bindings[0].to_string(),
        "helper : 'a -> 'a where 'a: Standalone.Step"
    );
}

#[test]
fn explicit_bounds_do_not_silently_accumulate_requirements() {
    rejects(
        &format!("{STEP}let helper<'a> (x : 'a) : 'a = Step.step x"),
        "undeclared trait bound",
    );
    rejects(
        &format!(
            "{STEP}trait Other {{ let other : Self -> Self }}\nlet helper<'a: Step> (x : 'a) = Other.other x"
        ),
        "undeclared trait bound",
    );
    rejects(
        &format!("{STEP}let implicit x = Step.step x\nlet helper<'a> (x : 'a) = implicit x"),
        "undeclared trait bound",
    );
}

#[test]
fn explicit_type_parameters_cannot_specialize_merge_or_escape_the_header() {
    for (source, message) in [
        ("let bad<'a> (x : 'a) : 'a = 1i32", "cannot specialize"),
        (
            "let bad<'a, 'b> (x : 'a) (y : 'b) = if true then x else y",
            "universally distinct",
        ),
        (
            "let bad<'a> (x : 'a) : 'b = x",
            "undeclared explicit type parameter",
        ),
        ("let bad<'a> (x : 'a) = x + 1", "undeclared trait bound"),
        ("let bad<'a> x = x", "unused or constrained"),
        (
            "let fixed (x : I32) = x\nlet bad<'a> (x : 'a) = fixed x",
            "cannot specialize",
        ),
        (
            "let outer captured = let inner<'a> (value : 'a) : 'a = captured in inner",
            "captured monomorphic",
        ),
    ] {
        rejects(source, message);
    }
    assert_eq!(
        check("let identity<'a> (x : 'a) : 'a = x").bindings[0]
            .ty
            .to_string(),
        "'a -> 'a"
    );
}

#[test]
fn declared_marker_bounds_are_enforced_even_without_method_calls() {
    let prefix =
        "trait Marker {}\nimpl Marker for I32 {}\nlet identity<'a: Marker> (x : 'a) : 'a = x\n";
    let checked = check(&format!("{prefix}let answer = identity 42i32"));
    assert_eq!(checked.bindings[0].predicates.len(), 1);
    rejects(
        &format!("{prefix}let wrong = identity true"),
        "no implementation",
    );
}

#[test]
fn multiple_bounds_and_transitive_calls_are_deduplicated() {
    let checked = check(&format!(
        "{STEP}trait Keep {{ let keep : Self -> Self }}\nimpl Keep for Bool {{ let keep x = x }}\nlet both<'a: Step + Keep> (x : 'a) = Keep.keep (Step.step x)\nlet wrapper x = both x\nlet answer = wrapper true"
    ));
    assert_eq!(checked.bindings[0].predicates.len(), 2);
    assert_eq!(checked.bindings[1].predicates.len(), 2);
    assert_eq!(checked.bindings[2].ty.to_string(), "Bool");
}

#[test]
fn associated_outputs_stay_projected_until_self_is_known() {
    let checked = check(&format!(
        "{COMBINE}let combine x y = Combine.combine x y\nlet numeric = combine 1i32 2\nlet boolean = combine true false"
    ));
    assert_eq!(
        checked.bindings[0].to_string(),
        "combine : 'a -> 'a -> Standalone.Combine.Output<'a> where 'a: Standalone.Combine"
    );
    assert_eq!(checked.bindings[1].ty.to_string(), "Bool");
    assert_eq!(checked.bindings[2].ty.to_string(), "String");
}

#[test]
fn qualified_projection_annotations_resolve_and_require_their_bound() {
    let checked = check(&format!(
        "{COMBINE}let combine<'a: Combine> (x : 'a) (y : 'a) : Combine.Output<'a> = Combine.combine x y\nlet answer : Combine.Output<I32> = combine 1i32 2"
    ));
    assert_eq!(checked.bindings[1].ty.to_string(), "Bool");
    rejects(
        &format!(
            "{COMBINE}let combine<'a> (x : 'a) (y : 'a) : Combine.Output<'a> = Combine.combine x y"
        ),
        "undeclared trait bound",
    );
}

#[test]
fn generic_associated_projection_arguments_follow_self() {
    let checked = check(
        "open Alloc.String (from)\nopen Core.Option\ntrait Wrap { type Wrapped<'a>; let wrap : Self -> 'a -> Wrapped<'a> }\nimpl Wrap for Bool { type Wrapped<'a> = Option<'a>; let wrap _ value = Some value }\nlet lift<'s: Wrap, 'a> (self : 's) (value : 'a) : Wrap.Wrapped<'s, 'a> = Wrap.wrap self value\nlet number = lift true 1u8\nlet text = lift false (String.from \"text\")",
    );
    assert_eq!(
        checked.bindings[0].to_string(),
        "lift : 'a -> 'b -> Standalone.Wrap.Wrapped<'a, 'b> where 'a: Standalone.Wrap"
    );
    assert!(checked.bindings[1].ty.to_string().ends_with("Option<U8>"));
    assert!(
        checked.bindings[2]
            .ty
            .to_string()
            .ends_with("Option<String>")
    );
}

#[test]
fn generic_let_bind_infers_only_an_identified_action_family() {
    let checked = check(
        "open Core.Monad\nlet lift_again (action : Monad.Action<'m, 'a>) = let* value = action in Monad.pure value",
    );
    assert_eq!(checked.bindings[0].predicates.len(), 1);
    assert_eq!(
        checked.bindings[0].predicates[0].trait_name,
        "Core.Monad.Monad"
    );
    rejects(
        "open Core.Monad\nlet bad<'m, 'a> (action : Monad.Action<'m, 'a>) = let* x = action in Monad.pure x",
        "undeclared trait bound",
    );
    rejects(
        "open Core.Monad\nlet bad value = let* x = Monad.pure value in Monad.pure x",
        "ambiguous generic let*",
    );
    rejects(
        "open Core.Monad\nlet bad<'m: Monad, 'a> (action : Monad.Action<'m, 'a>) = let* x = action in x",
        "generic let* continuation must return a Monad.Action",
    );
    rejects(
        "open Core.Monad\nlet bad \
         (action : Monad.Action<'m, 'a>) (next : Monad.Action<'n, 'a>) = let* _ = action in next",
        "cannot prove associated type equality",
    );
    rejects(
        "open Core.Monad\nlet bad flag (left : Monad.Action<'m, 'a>) \
         (right : Monad.Action<'n, 'a>) = \
         let* value = if flag then left else right in Monad.pure value",
        "cannot prove associated type equality",
    );
}

#[test]
fn monad_projection_context_requires_explicit_evidence_and_keeps_types_distinct() {
    rejects(
        "open Core.Monad\nlet lift value = Monad.pure value",
        "ambiguous trait constraint",
    );
    rejects(
        "open Core.Monad\nlet lift<'m, 'a> (value : 'a) : Monad.Action<'m, 'a> = Monad.pure value",
        "cannot prove associated type equality",
    );
    rejects(
        "open Core.Monad\nlet convert<'m: Monad, 'n: Monad, 'a> (action : Monad.Action<'m, 'a>) : Monad.Action<'n, 'a> = action",
        "cannot prove associated type equality",
    );
    rejects(
        "open Core.Monad\nlet convert<'m: Monad, 'a, 'b> (value : 'a) : Monad.Action<'m, 'b> = Monad.pure value",
        "cannot prove associated type equality",
    );
    let lift = "open Core.IO\nopen Core.Monad\nlet lift<'m: Monad, 'a> (value : 'a) : Monad.Action<'m, 'a> = Monad.pure value\n";
    rejects(
        &format!("{lift}let action : IO<I32> = lift 1i32"),
        "cannot prove associated type equality",
    );
    rejects(
        &format!("{lift}let action : Monad.Action<IO<Unit>, Bool> = lift 1i32"),
        "cannot unify I32 with Bool",
    );
}

#[test]
fn predicates_can_depend_on_another_traits_associated_output() {
    let checked = check(&format!(
        "{COMBINE}{STEP}let helper x y = Step.step (Combine.combine x y)\nlet answer = helper 1i32 2"
    ));
    assert_eq!(checked.bindings[0].predicates.len(), 2);
    assert_eq!(checked.bindings[1].ty.to_string(), "Bool");
    rejects(
        &format!(
            "{COMBINE}{STEP}let helper x y = Step.step (Combine.combine x y)\nlet wrong = helper true false"
        ),
        "no implementation",
    );
}

#[test]
fn projection_arity_names_and_unsupported_declaration_contexts_are_diagnosed() {
    for (suffix, message) in [
        ("let bad (x : Combine.Output) = x", "including Self"),
        (
            "let bad (x : Combine.Output<I32, Bool>) = x",
            "including Self",
        ),
        (
            "let bad (x : Combine.Missing<I32>) = x",
            "has no associated type",
        ),
        (
            "type Bad = Bad of Combine.Output<I32>",
            "value binding signature",
        ),
    ] {
        rejects(&format!("{COMBINE}{suffix}"), message);
    }
}

#[test]
fn projections_are_not_injective_and_generic_equalities_are_not_assumed() {
    rejects(
        &format!(
            "{COMBINE}let distinct<'a: Combine, 'b: Combine> (x : 'a) (y : 'b) : Combine.Output<'a> = if true then Combine.combine x x else Combine.combine y y"
        ),
        "cannot prove associated type equality",
    );
    rejects(
        &format!("{COMBINE}let wrong<'a: Combine> (x : 'a) : Bool = Combine.combine x x"),
        "cannot prove associated type equality",
    );
    rejects(
        "trait Make { type Output; let make : Unit -> Output }\nimpl Make for I32 { type Output = Bool; let make _ = true }\nlet ambiguous _ = Make.make ()",
        "ambiguous trait constraint",
    );
}

#[test]
fn implementation_bodies_cannot_add_undeclared_method_constraints() {
    rejects(
        "trait Step { let step : Self -> Self }\ntrait Identity { let identity : Self -> 'a -> 'a }\nimpl Identity for I32 { let identity _ x = Step.step x }",
        "undeclared trait bounds",
    );
}

#[test]
fn public_signatures_cannot_hide_private_traits_in_bounds_or_projections() {
    rejects(
        &format!("{STEP}pub let helper x = Step.step x"),
        "public interface exposes private trait",
    );
    rejects(
        &format!("{COMBINE}pub let helper x = Combine.combine x x"),
        "public interface exposes private trait",
    );
}

#[test]
fn imported_predicates_are_checked_without_importing_the_trait_unqualified() {
    let mut fixture = Fixture::new("open Helpers (helper)\nlet number = helper 1i32");
    fixture.write("Helpers.arem", "pub trait Step { let step : Self -> Self }\nimpl Step for I32 { let step x = x + 1 }\npub let helper x = Step.step x");
    let checked = fixture.checked().unwrap();
    assert_eq!(checked.entry().bindings[0].ty.to_string(), "I32");
    fixture.write(
        "Main.arem",
        "open Helpers (helper)\nlet wrong = helper true",
    );
    let error = fixture.checked().unwrap_err();
    assert!(error.path.ends_with("Main.arem"));
    assert!(error.diagnostic.message.contains("no implementation"));
    assert!(error.diagnostic.span.start > 0);
}

#[test]
fn imported_projection_signatures_keep_qualified_trait_identities() {
    let mut fixture = Fixture::new("open Helpers (combine)\nlet answer = combine 1i32 2");
    fixture.write("Helpers.arem", "pub trait Combine { type Output; let combine : Self -> Self -> Output }\nimpl Combine for I32 { type Output = Bool; let combine x y = x < y }\npub let combine x y = Combine.combine x y");
    assert_eq!(
        fixture.checked().unwrap().entry().bindings[0]
            .ty
            .to_string(),
        "Bool"
    );
}

#[test]
fn cli_displays_shared_type_variable_names_and_deterministic_constraints() {
    let fixture = Fixture::new(&format!("{STEP}let twice x = Step.step (Step.step x)"));
    let output = fixture.command(&["--check", "Main.arem"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "twice : 'a -> 'a where 'a: Main.Step\n"
    );
}

#[test]
fn generic_dispatch_lowering_executes_checked_implementations() {
    let mut fixture = Fixture::new(&format!(
        "open Core.IO\n{STEP}let helper x = Step.step x\nlet main = if helper 1i32 = 2 then print_line \"next stage\" else pure ()"
    ));
    assert!(fixture.command(&["--check", "Main.arem"]).status.success());
    fixture.stdout("next stage\n");
}

#[test]
fn concrete_projection_annotations_and_erased_marker_evidence_still_execute() {
    Fixture::new(&format!("open Core.IO\n{STEP}let outer x = let local _ = Step.step x in let typed : I32 = x in local ()\nlet main = if outer 41 = 42 then print_line \"late context\" else pure ()")).stdout("late context\n");
    Fixture::new(&format!("open Core.IO\n{COMBINE}let answer : Combine.Output<I32> = Combine.combine 1i32 2\nlet main = if answer then print_line \"concrete\" else pure ()")).stdout("concrete\n");
    Fixture::new("open Alloc.String (from)\nopen Core.IO\ntrait Marker {}\nimpl Marker for I32 {}\nlet identity<'a: Marker> (x : 'a) : 'a = x\nlet main = if identity 42i32 = 42 then print_line (String.from \"marker\") else pure ()").stdout("marker\n");
    Fixture::new(&format!("open Core.IO\n{STEP}let outer (x : I32) = let unused y = Step.step y in x\nlet main = if outer 42 = 42 then print_line \"unused\" else pure ()")).stdout("unused\n");
}

#[test]
fn constrained_example_checks_both_inferred_and_explicit_signatures() {
    let checked = check(include_str!("../../../examples/Constrained.arem"));
    assert_eq!(checked.bindings[0].predicates.len(), 1);
    assert_eq!(checked.bindings[1].predicates.len(), 1);
    assert_eq!(checked.bindings[2].ty.to_string(), "I32");
    assert_eq!(checked.bindings[3].ty.to_string(), "Bool");
}

#[test]
fn recursive_function_constraints_are_inferred_without_executing_recursion() {
    let checked = check(&format!(
        "{STEP}let rec helper x = if false then x else Step.step (helper x)"
    ));
    assert_eq!(
        checked.bindings[0].to_string(),
        "helper : 'a -> 'a where 'a: Standalone.Step"
    );
}
