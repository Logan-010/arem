use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

struct Fixture {
    root: PathBuf,
}
impl Fixture {
    fn new(source: &str) -> Self {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/aremc-library-trait-tests")
            .join(format!(
                "{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        fs::create_dir_all(&root).unwrap();
        let fixture = Self { root };
        fixture.write("Main.arem", source);
        fixture
    }
    fn write(&self, name: &str, source: &str) {
        fs::write(self.root.join(name), source).unwrap();
    }
    fn emit(&self, no_std: bool) -> String {
        let checked = aremc::project::check_file(&self.root.join("Main.arem"), None).unwrap();
        if no_std {
            aremc::codegen::emit_rust_no_std(&checked)
        } else {
            aremc::codegen::emit_rust(&checked)
        }
        .unwrap()
    }
    fn rustc(&self, source: &str, args: &[&str], output: &str) -> Output {
        Command::new("rustc")
            .current_dir(&self.root)
            .args(["--edition=2024", "-Dwarnings", source])
            .args(args)
            .args(["-o", output])
            .output()
            .unwrap()
    }
    fn compile(&self, no_std: bool) -> Output {
        let rust = self.emit(no_std);
        assert_eq!(rust, self.emit(no_std));
        self.write("generated.rs", &rust);
        self.rustc(
            "generated.rs",
            &["--crate-type=rlib", "--crate-name=traits"],
            "libtraits.rlib",
        )
    }
    fn run(&self, source: &str, no_std: bool) {
        succeeds(self.compile(no_std));
        self.run_consumer(source);
    }
    fn run_consumer(&self, source: &str) {
        self.write("consumer.rs", source);
        succeeds(self.rustc(
            "consumer.rs",
            &["--extern", "traits=libtraits.rlib"],
            "consumer",
        ));
        succeeds(Command::new(self.root.join("consumer")).output().unwrap());
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        for entry in fs::read_dir(&self.root).unwrap() {
            let _ = fs::remove_file(entry.unwrap().path());
        }
        let _ = fs::remove_dir(&self.root);
    }
}
fn succeeds(output: Output) {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

const ADD: &str = "pub pure foreign trait Add<'rhs> = rust \"core::ops::Add\" { type Output; let add : Self -> FnOnce<'rhs, Output> }\nforeign impl Add<I32> for I32 { type Output = I32 }\n";

#[test]
fn constrained_exports_keep_rust_generics_and_associated_outputs() {
    let fixture = Fixture::new(&format!(
        "{ADD}pub let add<'a: Add<'b>, 'b> (left : 'a) (right : 'b) : Add.Output<'a, 'b> = Add.add left right"
    ));
    for no_std in [false, true] {
        fixture.run("struct Left(i32); struct Right(i32); impl core::ops::Add<Right> for Left { type Output = i32; fn add(self, other: Right) -> i32 { self.0 + other.0 } } fn main() { assert_eq!(traits::add(20i32, 22), 42); assert_eq!(traits::add(Left(20), Right(22)), 42); }", no_std);
    }
}

#[test]
fn inferred_bounds_and_imported_helpers_are_preserved() {
    let fixture = Fixture::new("open Helpers\npub let add left right = combine left right");
    fixture.write(
        "Helpers.arem",
        &format!("{ADD}pub let combine left right = Add.add left right"),
    );
    fixture.run("fn main() { assert_eq!(traits::add(20u64, 22u64), 42); assert_eq!(traits::add(1.0f64, 0.5f64), 1.5); }", true);
}

#[test]
fn concrete_calls_and_rust_method_renames_work() {
    let fixture = Fixture::new(
        "pub pure foreign trait Compare<'rhs> = rust \"core::cmp::PartialOrd\" { let less : &Self -> &'rhs -> Bool = rust \"lt\" }\nforeign impl Compare<String> for String {}\npub let less (left : &String) (right : &String) = Compare.less left right",
    );
    fixture.run(
        "fn main() { assert!(traits::less(&String::from(\"a\"), &String::from(\"b\"))); }",
        true,
    );
}

#[test]
fn unused_false_evidence_and_wrong_method_contracts_fail_in_rustc() {
    for source in [
        "pub pure foreign trait Copy = rust \"core::marker::Copy\" {}\nforeign impl Copy for String {}\npub let identity value = value",
        "pub pure foreign trait Clone = rust \"core::clone::Clone\" { let clone : &Self -> Bool }\nforeign impl Clone for String {}\npub let identity value = value",
        "pub pure foreign trait Add = rust \"core::ops::Add\" { type Output; let add : Self -> Self -> Output }\nforeign impl Add for I32 { type Output = Bool }\npub let identity value = value",
    ] {
        let fixture = Fixture::new(source);
        let output = fixture.compile(false);
        assert!(!output.status.success(), "{source}");
        assert!(String::from_utf8_lossy(&output.stderr).contains("error"));
    }
}

#[test]
fn nullary_trait_calls_evaluate_unit_arguments() {
    let fixture = Fixture::new(
        "pub pure foreign trait Default = rust \"core::default::Default\" { let default : Unit -> Self }\nforeign impl Default for I32 {}\npub let zero (_ : Unit) : I32 = Default.default ()",
    );
    fixture.run("fn main() { assert_eq!(traits::zero(()), 0); }", true);
}

#[test]
fn bounded_calls_do_not_add_clone_or_copy_requirements() {
    let fixture = Fixture::new(
        "pub pure foreign trait Clone = rust \"core::clone::Clone\" { let clone : &Self -> Self }\nforeign impl Clone for String {}\npub let copy value = Clone.clone &value",
    );
    fixture.run("fn main() { let value = String::from(\"owned\"); assert_eq!(traits::copy(value), \"owned\"); }", true);
}

#[test]
fn native_traits_and_implementations_are_callable_from_rust() {
    let fixture = Fixture::new(
        "pub trait Combine { type Output; let combine : Self -> Self -> Output }\nimpl Combine for I32 { type Output = Bool; let combine left right = left < right }\npub let combine left right = Combine.combine left right",
    );
    fixture.run("struct Value(String); impl traits::Combine for Value { type Output = String; fn combine(left: Self, right: Self) -> String { left.0 + &right.0 } } fn main() { assert!(traits::combine(1i32, 2i32)); assert!(<i32 as traits::Combine>::combine(1, 2)); assert_eq!(traits::combine(Value(String::from(\"a\")), Value(String::from(\"b\"))), \"ab\"); }", true);
}

#[test]
fn imported_native_methods_keep_definition_site_helpers() {
    let fixture = Fixture::new("open Helpers\npub let apply value = Transform.apply value");
    fixture.write("Helpers.arem", "let increment value = value + 1\npub trait Transform { let apply : Self -> Self }\nimpl Transform for I32 { let apply value = increment value }\npub let direct (value : I32) = Transform.apply value");
    fixture.run("fn main() { assert_eq!(traits::apply(41i32), 42); }", false);
}

#[test]
fn parameterized_native_traits_preserve_operand_and_output_types() {
    let fixture = Fixture::new(
        "pub trait Join<'rhs> { type Output; let join : Self -> 'rhs -> Output }\nimpl Join<Bool> for I32 { type Output = I32; let join number flag = if flag then number else 0 }\npub let join left right = Join.join left right",
    );
    fixture.run("fn main() { assert_eq!(traits::join(42i32, true), 42); assert_eq!(<i32 as traits::Join<bool>>::join(42, false), 0); }", true);
}

#[test]
fn concrete_native_dispatch_does_not_need_a_generic_export() {
    let fixture = Fixture::new(
        "trait Step { let step : Self -> Self }\nimpl Step for I32 { let step value = value + 1 }\npub let step (value : I32) = Step.step value",
    );
    fixture.run("fn main() { assert_eq!(traits::step(41), 42); }", true);
}

#[test]
fn public_native_marker_traits_emit_even_without_function_roots() {
    let fixture = Fixture::new("pub trait Marker {}\nimpl Marker for I32 {}");
    fixture.run(
        "fn marked<T: traits::Marker>(_: T) {} fn main() { marked(42i32); }",
        true,
    );
}

#[test]
fn native_methods_keep_universally_generic_parameters() {
    let fixture = Fixture::new(
        "pub trait Choose { let second : Self -> 'a -> 'a }\nimpl Choose for I32 { let second _ value = value }\npub let second first value = Choose.second first value",
    );
    fixture.run("fn main() { assert_eq!(traits::second(0i32, String::from(\"owned\")), \"owned\"); assert!(<i32 as traits::Choose>::second(0, true)); }", true);
}

#[test]
fn concrete_foreign_types_are_exported_as_native_rust_aliases() {
    let fixture = Fixture::new(
        "pub foreign type Duration = rust \"core::time::Duration\"\npub let identity (value : Duration) : Duration = value",
    );
    fixture.run("fn main() { let value: traits::Duration = core::time::Duration::from_secs(42); assert_eq!(traits::identity(value).as_secs(), 42); }", true);
}

#[test]
fn generic_foreign_types_preserve_nested_native_arguments_for_rust_consumers() {
    let fixture = Fixture::new(
        r#"
open Shapes (Maybe)
pub foreign type Outcome<'value, 'error> = rust "core::result::Result"
pub foreign type Owned<'a> = rust "alloc::boxed::Box"
pub let keep (value : Outcome<Maybe<Owned<'a>>, 'e>) = value
"#,
    );
    fixture.write(
        "Shapes.arem",
        r#"pub foreign type Maybe<'a> = rust "core::option::Option""#,
    );
    fixture.run(
        r#"
struct Payload(String);

fn main() {
    let owned: traits::Owned<Payload> = Box::new(Payload(String::from("owned")));
    let value: traits::Outcome<Option<Box<Payload>>, bool> = Ok(Some(owned));
    assert_eq!(traits::keep(value).unwrap().unwrap().0, "owned");
    assert_eq!(traits::keep::<i32, _>(Err("error")), Err("error"));
}
"#,
        true,
    );
}

#[test]
fn foreign_type_lifetimes_preserve_independent_borrows_for_rust_consumers() {
    let fixture = Fixture::new(
        r#"
open Text (Chars)
pub foreign type Items<lifetime 'env, 'item> = rust "core::slice::Iter"

pub let keep<lifetime 'left, lifetime 'right, 'item>
    (items : Items<'left, 'item>) (_ : Chars<'right>) : Items<'left, 'item> =
  items
"#,
    );
    fixture.write(
        "Text.arem",
        r#"pub foreign type Chars<lifetime 'env> = rust "core::str::Chars""#,
    );
    fixture.run(
        r#"
struct Item(String);

fn main() {
    let items = [Item(String::from("borrowed"))];
    let mut iter: traits::Items<'_, Item> = {
        let temporary = String::from("this borrow ends first");
        traits::keep(items.iter(), temporary.chars())
    };
    assert!(core::ptr::eq(iter.next().unwrap(), &items[0]));
    assert_eq!(items[0].0, "borrowed");
}
"#,
        true,
    );
    fixture.write(
        "consumer.rs",
        r#"
fn escape<'a>() -> traits::Items<'a, i32> {
    let local = [42];
    traits::keep(local.iter(), "unrelated".chars())
}

fn main() { let _ = escape(); }
"#,
    );
    let output = fixture.rustc(
        "consumer.rs",
        &["--extern", "traits=libtraits.rlib"],
        "consumer",
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(
        stderr.contains("error[E0515]") && stderr.contains("local"),
        "{stderr}"
    );
}

#[test]
fn foreign_type_lifetime_arguments_are_checked_at_both_boundaries() {
    let declaration = r#"pub foreign type Items<lifetime 'env, 'item> = rust "core::slice::Iter""#;
    for (binding, expected) in [
        (
            "let keep (items : Items<I32>) = items",
            "expects 2 type argument(s)",
        ),
        (
            "let keep (items : Items<I32, I32>) = items",
            "expected a declared lifetime argument",
        ),
        (
            "let keep<'item> (items : Items<'item, I32>) = items",
            "undeclared lifetime `'item`",
        ),
    ] {
        let error = aremc::check(&format!("{declaration}\n{binding}")).unwrap_err();
        assert!(error.message.contains(expected), "{binding}\n{error}");
    }

    let wrong = Fixture::new(
        r#"pub foreign type Wrong<lifetime 'a, lifetime 'b> = rust "core::str::Chars""#,
    );
    let output = wrong.compile(true);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(stderr.contains("error[E0107]"), "{stderr}");
}

#[test]
fn generic_foreign_type_arity_is_checked_at_both_boundaries() {
    let declaration = r#"pub foreign type Maybe<'a> = rust "core::option::Option""#;
    let error =
        aremc::check(&format!("{declaration}\nlet keep (value : Maybe) = value")).unwrap_err();
    assert!(error.message.contains("expects 1 type argument"));

    let fixture = Fixture::new(r#"pub foreign type Wrong<'a, 'b> = rust "core::option::Option""#);
    let output = fixture.compile(true);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("E0107"), "{stderr}");
}

#[test]
fn associated_type_arguments_follow_rust_trait_arguments() {
    let fixture = Fixture::new(
        r#"
pub trait Wrap<'tag> {
  type Wrapped<'a, 'b>;
  type Fixed<'a>;
  let wrap : Self -> 'a -> 'b -> Wrapped<'a, 'b>;
  let fixed : Self -> Fixed<'a>
}
impl Wrap<I32> for Bool {
  type Wrapped<'a, 'b> = 'b * 'a;
  type Fixed<'a> = Bool;
  let wrap _ first second = (second, first);
  let fixed value = value
}
pub let lift<'s: Wrap<I32>, 'a, 'b> (target : 's) (first : 'a) (second : 'b)
  : Wrap.Wrapped<'s, I32, 'a, 'b> = Wrap.wrap target first second
"#,
    );
    fixture.run(
        r#"
fn main() {
    let actual: <bool as traits::Wrap<i32>>::Wrapped<String, u8> =
        traits::lift(true, String::from("owned"), 42u8);
    assert_eq!(actual, (42, String::from("owned")));
    assert!(<bool as traits::Wrap<i32>>::fixed::<String>(true));
}
"#,
        true,
    );
}

#[test]
fn bundled_monad_gat_accepts_a_rust_implementation_and_consuming_continuation() {
    let fixture = Fixture::new("");
    let output = Command::new(env!("CARGO_BIN_EXE_aremc"))
        .current_dir(&fixture.root)
        .args([
            "--emit-rust",
            "--no-std",
            "--bundled",
            "Core.Monad",
            "-o",
            "generated.rs",
        ])
        .output()
        .unwrap();
    succeeds(output);
    succeeds(fixture.rustc(
        "generated.rs",
        &["--crate-type=rlib", "--crate-name=traits"],
        "libtraits.rlib",
    ));
    fixture.run_consumer(
        r#"
use traits::Monad;

struct Maybe;
impl Monad for Maybe {
    type Action<T> = Option<T>;
    fn pure<T>(value: T) -> Option<T> { Some(value) }
    fn bind<A, B, F>(action: Option<A>, next: F) -> Option<B>
    where F: FnOnce(A) -> Option<B> {
        action.and_then(next)
    }
}

fn main() {
    let captured = String::from("owned");
    let action: <Maybe as Monad>::Action<u8> = Maybe::pure(42);
    assert_eq!(Maybe::bind(action, |value| Some((value, captured))),
               Some((42, String::from("owned"))));
}
"#,
    );
}

#[test]
fn bundled_result_monad_keeps_the_error_type_in_native_libraries() {
    let fixture = Fixture::new(
        r#"
open Core.Monad
open Core.Result (Result, Result (Ok))

pub let lift (flag : Bool) : Monad.Action<Result<Unit, 'e>, Bool> =
  Monad.pure flag

pub let discard (source : Result<I32, 'e>) : Result<Bool, 'e> =
  let* _ = source in Ok true
"#,
    );
    fixture.run(
        r#"
fn main() {
    assert_eq!(traits::lift::<String>(true), Ok(true));
    assert_eq!(traits::discard::<String>(Ok(42)), Ok(true));
    assert_eq!(traits::discard(Err(String::from("original"))), Err(String::from("original")));
}
"#,
        true,
    );
}

#[test]
fn source_family_implementations_export_generic_rust_trait_methods() {
    let fixture = Fixture::new(
        r#"
pub trait Flow {
  type Action<'a>;
  let pure : 'a -> Action<'a>;
  let bind : Action<'a> -> FnOnce<FnOnce<'a, Action<'b>>, Action<'b>>
}
pub type Wrap<'a> = Wrap of 'a
impl<'a> Flow for Wrap<'a> {
  type Action<'a> = Wrap<'a>;
  let pure value = Wrap value;
  let bind (action : Wrap<'a>) =
    fun once (next : FnOnce<'a, Wrap<'b>>) -> match action with | Wrap value -> next value
}
pub let unwrap action = match action with | Wrap value -> value
"#,
    );
    fixture.run(
        r#"
use traits::{Flow, Wrap};

fn main() {
    let action = Wrap::<()>::pure(42);
    let owned = String::from("owned");
    let action = Wrap::<bool>::bind(action, |value| Wrap::<()>::pure((value, owned)));
    assert_eq!(traits::unwrap(action), (42, String::from("owned")));
}
"#,
        true,
    );
}

#[test]
fn rust_consumers_call_explicit_and_inferred_monad_functions() {
    let fixture = Fixture::new(
        r#"
open Core.Monad
pub type Wrap<'a> = Wrap of 'a
impl<'a> Monad for Wrap<'a> {
  type Action<'a> = Wrap<'a>;
  let pure value = Wrap value;
  let bind (action : Wrap<'a>) =
    fun once (next : FnOnce<'a, Wrap<'b>>) -> match action with | Wrap value -> next value
}
pub type Other<'a> = Other of 'a | Missing
impl<'a> Monad for Other<'a> {
  type Action<'a> = Other<'a>;
  let pure value = Other value;
  let bind (action : Other<'a>) =
    fun once (next : FnOnce<'a, Other<'b>>) ->
      match action with | Other value -> next value | Missing -> Missing
}
pub let sequence (action : Wrap<'a>) (next : FnOnce<'a, Wrap<'b>>) =
  let* value = action in next value
pub let sequence_generic<'m: Monad, 'a, 'b>
  (action : Monad.Action<'m, 'a>) (next : FnOnce<'a, Monad.Action<'m, 'b>>) =
  let* value = action in next value
pub let sequence_inferred
  (action : Monad.Action<'m, 'a>) (next : FnOnce<'a, Monad.Action<'m, 'b>>) =
  let* value = action in next value
pub let replace_inferred (action : Monad.Action<'m, 'a>) value =
  let replaced = let* _ = action in Monad.pure value in
  replaced
pub let replace<'m: Monad, 'a, 'b> (action : Monad.Action<'m, 'a>) (value : 'b)
  : Monad.Action<'m, 'b> =
  let* _ = action in Monad.pure value
pub let from_value<'m: Monad, 'a> (value : 'a) : Monad.Action<'m, 'a> =
  let* lifted = Monad.pure value in
  let* again = Monad.pure lifted in Monad.pure again
pub let lift<'m: Monad, 'a> (value : 'a) : Monad.Action<'m, 'a> = Monad.pure value
pub let build (value : U32) : Monad.Action<Wrap<Unit>, U32> = lift value
pub let pair<'left: Monad, 'right: Monad, 'a, 'b>
  (action : Monad.Action<'left, 'a>) (value : 'b)
  : Monad.Action<'left, 'a> * Monad.Action<'right, 'b> = (action, Monad.pure value)
pub let unwrap action = match action with | Wrap value -> value
"#,
    );
    fixture.run(
        r#"
use traits::{Other, Wrap};

fn main() {
    let action: Wrap<i32> = traits::lift::<Wrap<()>, _>(42);
    assert_eq!(traits::unwrap(traits::build(19)), 19);
    let captured = String::from("owned");
    let action = traits::sequence_generic::<Wrap<()>, _, _, _>(
        action, |value| Wrap::Wrap((value, captured)));
    let action = traits::sequence(action, Wrap::Wrap);
    assert_eq!(traits::unwrap(action), (42, String::from("owned")));
    let (left, right) = traits::pair::<Wrap<()>, Other<()>, _, _>(
        Wrap::Wrap(7u8), String::from("second"));
    assert_eq!(traits::unwrap(left), 7);
    let Other::Other(right) =
        traits::replace::<Other<()>, _, _>(right, String::from("replacement"))
        else { panic!("present action returned no value"); };
    assert_eq!(right, "replacement");
    let absent: Other<String> = traits::sequence_generic::<Other<()>, _, _, _>(
        Other::<i32>::Missing, |_| panic!("skipped continuation ran"));
    assert!(matches!(absent, Other::Missing));
    let replaced = traits::replace_inferred::<Wrap<()>, _, _>(Wrap::Wrap(7u8), String::from("inferred"));
    assert_eq!(traits::unwrap(replaced), "inferred");
    let absent: Other<String> = traits::sequence_inferred::<Other<()>, _, _, _>(
        Other::<i32>::Missing, |_| panic!("skipped inferred continuation ran"));
    assert!(matches!(absent, Other::Missing));
    assert_eq!(traits::unwrap(traits::from_value::<Wrap<()>, _>(19)), 19);
}
"#,
        true,
    );
}

#[test]
fn generic_let_star_passes_instance_state_to_native_bind() {
    let fixture = Fixture::new(
        r#"
open Core.Monad
pub type Choice<'a> = Value of 'a | Empty
let enabled = false

impl<'a> Monad for Choice<'a> {
  type Action<'a> = Choice<'a>;
  let pure value = Value value;
  let bind (action : Choice<'a>) =
    fun once (next : FnOnce<'a, Choice<'b>>) ->
      if enabled then (match action with | Value value -> next value | Empty -> Empty)
      else Empty
}

pub let sequence<'m: Monad, 'a, 'b>
  (action : Monad.Action<'m, 'a>) (next : FnOnce<'a, Monad.Action<'m, 'b>>) =
  let* value = action in next value
"#,
    );
    fixture.run(
        r#"
use traits::{Choice, __arem_initialization::initialize};

fn main() {
    let instance = initialize();
    let result: Choice<i32> =
        instance.sequence::<Choice<()>, _, _, _>(Choice::Value(42), |_| panic!("continuation ran"));
    assert!(matches!(result, Choice::Empty));
}
"#,
        true,
    );
}

#[test]
fn fully_applied_consuming_stages_keep_owned_values_without_cloning() {
    let fixture = Fixture::new(
        "pub let pair left = fun once right -> (left, right)\npub let triple first = fun once second -> fun once third -> (first, second, third)",
    );
    fixture.run("struct Owned; fn main() { let pair = traits::pair(String::from(\"owned\"), Owned); assert_eq!(pair.0, \"owned\"); let triple = traits::triple(Owned, String::from(\"middle\"), true); assert_eq!(triple.1, \"middle\"); assert!(triple.2); }", true);
}

#[test]
fn uncurrying_does_not_make_invalid_reusable_captures_consuming() {
    let fixture = Fixture::new("pub let invalid (text : String) = fun (_ : Unit) -> text");
    let output = fixture.compile(true);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("FnOnce") || stderr.contains("cannot move"),
        "{stderr}"
    );
}

#[test]
fn bundled_operator_helpers_can_be_fully_applied_in_libraries() {
    let fixture = Fixture::new("open Core.Ops\npub let plus left right = add left right");
    fixture.run("fn main() { assert_eq!(traits::plus(20u64, 22u64), 42); assert_eq!(traits::plus(1.0f64, 0.5f64), 1.5); }", true);
}

#[test]
fn explicit_alloc_foreign_types_work_in_hosted_and_portable_libraries() {
    let fixture = Fixture::new(
        "pub foreign type Text = rust \"alloc::string::String\"\npub let identity (text : Text) : Text = text",
    );
    for no_std in [false, true] {
        fixture.run("fn main() { let text: traits::Text = String::from(\"allocated\"); assert_eq!(traits::identity(text), \"allocated\"); }", no_std);
    }
}

#[test]
fn recursive_native_methods_resolve_their_own_definition() {
    let fixture = Fixture::new(
        "pub trait Count { let count : Self -> Self }\nimpl Count for I32 { let rec count value = if value = 0 then 0 else count (value - 1) + 1 }\npub let count value = Count.count value",
    );
    fixture.run("fn main() { assert_eq!(traits::count(42i32), 42); }", true);
}

#[test]
fn unused_dependency_gats_do_not_block_unrelated_exports() {
    let fixture = Fixture::new("open Families\npub let identity value = value");
    fixture.write(
        "Families.arem",
        "pub trait Family { type Value<'a>; let wrap : Self -> 'a -> Value<'a> }",
    );
    fixture.run(
        "fn main() { assert_eq!(traits::identity(42i32), 42); }",
        true,
    );
}
