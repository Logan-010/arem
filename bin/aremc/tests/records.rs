use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
mod support;

static NEXT: AtomicU64 = AtomicU64::new(0);

struct Fixture {
    root: PathBuf,
    files: BTreeSet<PathBuf>,
}
impl Fixture {
    fn new(source: &str) -> Self {
        let parent =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/aremc-record-tests");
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
    fn check(&self) -> Result<aremc::project::CheckedProject, aremc::project::ProjectError> {
        aremc::project::check_file(&self.root.join("Main.arem"), None)
    }
    fn compile(&mut self) -> Output {
        let code = aremc::executable::emit_rust_bin(&self.check().unwrap()).unwrap();
        self.write("generated.rs", &code);
        self.files.insert(self.root.join("program"));
        Command::new("rustc")
            .args(["--edition=2024", "-Dwarnings"])
            .arg(self.root.join("generated.rs"))
            .arg("-o")
            .arg(self.root.join("program"))
            .output()
            .unwrap()
    }
    fn stdout(&mut self, expected: &str) {
        let output = self.compile();
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stderr),
            fs::read_to_string(self.root.join("generated.rs")).unwrap()
        );
        let output = Command::new(self.root.join("program")).output().unwrap();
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
        for file in &self.files {
            let _ = fs::remove_file(file);
        }
        let _ = fs::remove_dir(&self.root);
    }
}

const RECORD: &str = "type Record<'a> = { name: String; data: 'a };\n";

fn rejects(source: &str, message: &str) {
    let error = aremc::check(source).unwrap_err();
    assert!(error.message.contains(message), "{source}\n{error}");
}

#[test]
fn declarations_expressions_and_field_spans_preserve_generic_syntax() {
    let source = "type Record<'a> = { name: Str; pub data: 'a };\nlet record : Record<U8> = { name = \"λ\"; data = 42u8 };";
    // Module terminators are ;;, or optional ; following a record declaration.
    let source = source.trim_end_matches(';');
    let parsed = aremc::parser::parse(source).unwrap();
    let aremc::syntax::Item::Type(record) = &parsed.items[0] else {
        panic!()
    };
    assert_eq!(record.parameters, ["a"]);
    let fields = record.fields.as_ref().unwrap();
    assert!(!fields[0].public && fields[1].public);
    assert_eq!(
        &source[fields[1].span.start..fields[1].span.end],
        "pub data: 'a"
    );
    aremc::check(source).unwrap();
    aremc::check(
        "type Pair = { left: Bool, pub right: Bool, }\nlet pair = { right = true, left = false, }",
    )
    .unwrap();
}

#[test]
fn generic_construction_access_and_consuming_updates_execute() {
    Fixture::new(&format!("{RECORD}open Alloc.String (from)\nopen Core.IO\nlet make value = {{ name = String.from \"original\"; data = value }}\nlet record = make 41i32\nlet updated = {{ record with data = 42; name = String.from \"updated\" }}\nlet main = if updated.data = 42 then print_line updated.name else pure ()")).stdout("updated\n");
}

#[test]
fn borrowed_field_access_does_not_move_owned_payloads() {
    Fixture::new(&format!("{RECORD}open Alloc.String (from)\nopen Core.IO\nopen Core.Clone\nlet record = {{ name = String.from \"borrowed\"; data = 42 }}\nlet view = &record\nlet main = let* _ = print_line (clone view.name) in print_line record.name")).stdout("borrowed\nborrowed\n");
}

#[test]
fn destructuring_supports_nested_partial_and_borrowed_records() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nopen Core.Clone\ntype Inner = { value: String }\ntype Outer = { inner: Inner; flag: Bool }\nlet record = { flag = true; inner = { value = (String.from \"nested\") } }\nlet main = match &record with | { inner = { value = text } } -> print_line (clone text)").stdout("nested\n");
}

#[test]
fn record_patterns_preserve_correlations_between_fields() {
    rejects(
        "type Pair = { left: Bool; right: Bool }\nlet diagonal (pair : Pair) = match pair with | { left = true; right = true } -> true | { left = false; right = false } -> false",
        "non-exhaustive",
    );
    aremc::check("type Pair = { left: Bool; right: Bool }\nlet complete (pair : Pair) = match pair with | { left = true; right = true } -> true | { left = true; right = false } -> false | { left = false } -> false").unwrap();
    rejects(
        "type Pair = { left: Bool; right: Bool }\nlet unreachable (pair : Pair) = match pair with | { left = _ } -> true | { right = false } -> false",
        "unreachable match arm",
    );
}

#[test]
fn record_pattern_guards_do_not_establish_coverage() {
    rejects(
        "type Flag = { value: Bool }\nlet guarded (flag : Flag) = match flag with | { value = value } when value -> true",
        "non-exhaustive",
    );
    Fixture::new("open Alloc.String (from)\nopen Core.IO\ntype Flag = { value: Bool }\nlet record = { value = true }\nlet main = match record with | { value = value } when value -> print_line (String.from \"guarded\") | {} -> pure ()").stdout("guarded\n");
}

#[test]
fn empty_records_and_phantom_parameters_have_native_struct_representations() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\ntype Empty<'a> = {}\nlet record : Empty<String> = {}\nlet main = match record with | {} -> print_line (String.from \"empty\")").stdout("empty\n");
}

#[test]
fn record_diagnostics_cover_fields_generics_and_recursive_definitions() {
    for (source, message) in [
        (
            "type Bad = { value: I32; value: Bool }",
            "duplicate record field declaration",
        ),
        ("type Bad = { value: 'a }", "undeclared type variable"),
        (
            "type Bad<'a> = { value: Bad<Bad<'a>> }",
            "type-changing recursive arguments",
        ),
        (
            "type R = { value: I32 }\nlet x : R = { value = 1; value = 2 }",
            "duplicate record field",
        ),
        (
            "type R = { value: I32 }\nlet x : R = {}",
            "missing record field",
        ),
        (
            "type R = { value: I32 }\nlet x : R = { missing = 1 }",
            "unknown record field",
        ),
        (
            "type R = { value: I32 }\nlet x : R = { value = true }",
            "type mismatch",
        ),
        (
            "type R = { value: I32 }\nlet x = { value = 1 }\nlet bad = x.missing",
            "unknown record field",
        ),
        (
            "type R = { value: I32 }\nlet x = { value = 1 }\nlet bad = { &x with value = 2 }",
            "owned record",
        ),
        (
            "type R = { value: I32 }\nlet bad (x : R) = match x with | { value = x; value = y } -> x",
            "duplicate record pattern field",
        ),
    ] {
        rejects(source, message);
    }
}

#[test]
fn ambiguous_labels_require_context_and_nominal_types_remain_distinct() {
    rejects(
        "type A = { value: I32 }\ntype B = { value: I32 }\nlet ambiguous = { value = 1 }",
        "ambiguous record fields",
    );
    aremc::check("type A = { value: I32 }\ntype B = { value: I32 }\nlet first : A = { value = 1 }\nlet second : B = { value = 2 }").unwrap();
    rejects(
        "type A = { value: I32 }\ntype B = { value: I32 }\nlet first : A = { value = 1 }\nlet second : B = first",
        "type mismatch",
    );
}

const LIBRARY: &str = "open Alloc.String (from)\npub type Record = { name: String; pub age: U8 }\npub opaque type Handle = { hidden: String; pub age: U8 }\npub let create _ : Handle = { hidden = (String.from \"hidden\"); age = 7u8 }\n";

#[test]
fn nonopaque_records_allow_private_field_construction_and_updates() {
    let mut fixture = Fixture::new(
        "open Alloc.String (from)\nopen Core.IO\nopen Library (Record)\nlet record : Record = { name = (String.from \"private\"); age = 7u8 }\nlet updated = { record with name = (String.from \"replaced\"); age = 8u8 }\nlet main = if updated.age = 8u8 then print_line (String.from \"public access\") else pure ()",
    );
    fixture.write("Library.arem", LIBRARY);
    fixture.stdout("public access\n");
}

#[test]
fn opaque_records_expose_public_fields_and_patterns_but_not_construction() {
    let mut fixture = Fixture::new(
        "open Alloc.String (from)\nopen Core.IO\nopen Library\nlet handle = create ()\nlet main = match &handle with | { age = 7u8 } -> print_line (String.from \"opaque\") | {} -> pure ()",
    );
    fixture.write("Library.arem", LIBRARY);
    fixture.stdout("opaque\n");
    for source in [
        "open Alloc.String (from)\nopen Library\nlet record : Handle = { hidden = (String.from \"bad\"); age = 1u8 }",
        "open Library\nlet handle = create ()\nlet bad = { handle with age = 1u8 }",
    ] {
        fixture.write("Main.arem", source);
        assert!(
            fixture
                .check()
                .unwrap_err()
                .to_string()
                .contains("opaque records cannot be constructed or updated")
        );
    }
}

#[test]
fn private_fields_cannot_be_read_or_destructured_even_with_wildcards() {
    let mut fixture = Fixture::new("");
    fixture.write("Library.arem", LIBRARY);
    for source in [
        "open Alloc.String (from)\nopen Library\nlet record : Record = { name = (String.from \"private\"); age = 1u8 }\nlet bad = record.name",
        "open Library\nlet bad (record : Record) = match record with | { name = _ } -> ()",
        "open Library\nlet handle = create ()\nlet bad = handle.hidden",
        "open Library\nlet bad (handle : Handle) = match handle with | { hidden = value } -> value",
    ] {
        fixture.write("Main.arem", source);
        assert!(
            fixture
                .check()
                .unwrap_err()
                .to_string()
                .contains("is private"),
            "{source}"
        );
    }
}

#[test]
fn public_records_can_carry_private_named_types_without_exporting_the_names() {
    let library = "open Alloc.String (from)\ntype Secret = Secret of String\npub opaque type Seed = { pub token: Secret }\npub type Packet = { secret: Secret; pub age: U8 }\npub let seed _ : Seed = { token = Secret (String.from \"private type\") }\npub let read (packet : &Packet) : &String = match packet.secret with | Secret value -> value";
    let mut fixture = Fixture::new(
        "open Core.IO\nopen Core.Clone\nopen Library\nlet seed = seed ()\nlet packet : Packet = { secret = seed.token; age = 7u8 }\nlet updated = { packet with age = 8u8 }\nlet main = print_line (clone (read &updated))",
    );
    fixture.write("Library.arem", library);
    fixture.stdout("private type\n");
    fixture.write(
        "Main.arem",
        "open Library\nlet bad (value : Secret) = value",
    );
    assert!(
        fixture
            .check()
            .unwrap_err()
            .to_string()
            .contains("unknown type `Secret`")
    );
}

#[test]
fn field_and_update_evaluation_is_strict_source_order_and_once_only() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\ntype Record = { first: Unit; second: Unit }\nlet mark text = unsafe_perform_io (print_line text)\nlet create _ = let ignored = mark (String.from \"base\") in { second = mark (String.from \"second\"); first = mark (String.from \"first\") }\nlet updated = { create () with second = mark (String.from \"update second\"); first = mark (String.from \"update first\") }\nlet main = match updated with | {} -> print_line (String.from \"done\")").stdout("base\nsecond\nfirst\nupdate second\nupdate first\ndone\n");
}

#[test]
fn records_do_not_acquire_implicit_copy_or_clone_and_updates_consume_the_base() {
    for source in [
        "open Alloc.String (from)\nopen Core.IO\ntype R = { value: String }\nlet r = { value = (String.from \"owned\") }\nlet main = let* _ = print_line r.value in print_line r.value",
        "open Core.IO\ntype R = { value: U8 }\nlet r = { value = 1u8 }\nlet s = { r with value = 2u8 }\nlet main = if r.value = 1u8 then pure () else pure ()",
    ] {
        let output = Fixture::new(source).compile();
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("moved"));
    }
}

#[test]
fn higher_order_record_fields_and_recursive_captures_execute() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\ntype Holder = { call: FnOnce<I32, I32> }\nlet record : Holder = { call = fun once value -> value + 1 }\nlet rec step count value = if count = 0 then value else step (count - 1) (value + 1)\nlet main = if record.call (step 2 39) = 42 then print_line (String.from \"callable\") else pure ()").stdout("callable\n");
}

#[test]
fn record_errors_fail_cli_without_creating_partial_output() {
    let fixture = Fixture::new("type Record = { value: I32 }\nlet bad : Record = {}");
    for mode in ["--emit-rust", "--emit-rust-bin"] {
        let output_path = fixture.root.join(format!("{mode}.rs"));
        let output = Command::new(env!("CARGO_BIN_EXE_aremc"))
            .arg(mode)
            .arg(fixture.root.join("Main.arem"))
            .arg("-o")
            .arg(&output_path)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1));
        assert!(String::from_utf8_lossy(&output.stderr).contains("missing record field"));
        assert!(output.stdout.is_empty());
        assert!(!output_path.exists());
    }
}

#[test]
fn recursive_functions_capture_records_at_the_definition_site() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\ntype Step = { amount: I32 }\nlet step = { amount = 2 }\nlet rec sum count = if count = 0 then step.amount else sum (count - 1) + step.amount\nlet step = { amount = 99 }\nlet main = if sum 20 = 42 then print_line (String.from \"capture\") else pure ()").stdout("capture\n");
}

#[test]
fn record_matches_compose_with_algebraic_patterns_and_evaluate_the_subject_once() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nopen Core.Option\ntype Choice = { left: Option<Bool>; right: Bool }\nlet create _ = let effect = unsafe_perform_io (print_line (String.from \"subject\")) in { right = true; left = Some false }\nlet main = match create () with | { left = None } -> pure () | { left = Some true } -> pure () | { left = Some false; right = flag } when flag -> print_line (String.from \"matched\") | {} -> pure ()").stdout("subject\nmatched\n");
    rejects(
        "open Core.Option\ntype Choice = { left: Option<Bool>; right: Bool }\nlet incomplete (choice : Choice) = match choice with | { left = None } -> () | { left = Some true } -> ()",
        "non-exhaustive",
    );
}

#[test]
fn nested_shared_references_yield_one_shared_field_reference() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nopen Core.Clone\ntype R = { value: String }\nlet record = { value = (String.from \"nested references\") }\nlet view = &record\nlet nested = &view\nlet main = match nested with | { value = text } -> let* _ = print_line (clone text) in print_line (clone nested.value)").stdout("nested references\nnested references\n");
}

#[test]
fn records_support_ordinary_trait_implementations() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\ntype R = { value: I32 }\ntrait Get { let get : Self -> I32 }\nimpl Get for R { let get record = record.value }\nlet get record = Get.get record\nlet main = if get { value = 42 } = 42 then print_line (String.from \"record trait\") else pure ()").stdout("record trait\n");
}

#[test]
fn lowercase_module_paths_still_resolve_before_record_fields() {
    let mut fixture = Fixture::new(
        "open Alloc.String (from)\nopen Core.IO\nopen library\nlet value = library.make 42i32\nlet main = if value.data = 42 && library.Get.get 42i32 = 42 then print_line (String.from \"module paths\") else pure ()",
    );
    fixture.write("library.arem", "pub type Record<'a> = { pub data: 'a }\npub let make value = { data = value }\npub trait Get { let get : Self -> I32 }\nimpl Get for I32 { let get value = value }");
    fixture.stdout("module paths\n");
}

#[test]
fn explicit_borrowed_records_run_in_generated_executables() {
    Fixture::new(
        r#"
open Alloc.String (from)
open Core.IO
type View<lifetime 'env, 'a> = { value: &'env 'a }
let view<lifetime 'env, 'a> (value : &'env 'a) : View<'env, 'a> = { value = value }
let read<lifetime 'env, 'a> (view : View<'env, 'a>) : &'env 'a =
  match view with | { value = value } -> value

type Pair<lifetime 'left, lifetime 'right> = { left: &'left I32; right: &'right I32 }
let left<lifetime 'left, lifetime 'right> (pair : Pair<'left, 'right>) : &'left I32 =
  pair.left

let main =
  let owner = 42i32 in
  let borrowed = view (&owner) in
  let retained = let short = 7i32 in left { left = &owner; right = &short } in
  if *(read borrowed) = *retained then print_line (String.from "borrowed record") else pure ()
"#,
    )
    .stdout("borrowed record\n");
}

#[test]
fn explicit_borrowed_records_cannot_escape_in_generated_executables() {
    let output = Fixture::new(
        r#"
open Alloc.String (from)
open Core.IO
type View<lifetime 'env> = { value: &'env I32 }
let escape<lifetime 'env> (owner : I32) : View<'env> = { value = &owner }
let main =
  let escaped = escape 42i32 in
  if *escaped.value = 42 then print_line (String.from "escaped") else pure ()
"#,
    )
    .compile();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("cannot return value referencing function parameter"),
        "{stderr}"
    );
}

#[test]
fn borrowed_fields_cannot_escape_a_local_record() {
    let output = Fixture::new("open Alloc.String (from)\nopen Core.IO\ntype R = { value: String }\nlet escape (_ : Unit) : &String = let record = { value = (String.from \"local\") } in (&record).value\nlet main = pure ()\nlet borrowed = escape ()").compile();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("E0515"));
}

#[test]
fn record_fields_preserve_deferred_io_and_consuming_action_ownership() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\ntype Actions = { first: IO<Unit>; second: IO<Unit> }\nlet actions = { second = print_line (String.from \"second\"); first = print_line (String.from \"first\") }\nlet main = let* _ = actions.first in actions.second").stdout("first\nsecond\n");
}

#[test]
fn record_example_compiles_and_runs() {
    Fixture::new(include_str!("../../../examples/Records.arem")).stdout("answer\n");
}

#[test]
fn reusable_callable_record_fields_are_borrowed_for_calls_not_moved() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\ntype Functions = { call: I32 -> I32 }\nlet functions : Functions = { call = fun value -> value + 1 }\nlet view = &functions\nlet main = if functions.call 41 = 42 && functions.call 1 = 2 && ( *view.call) 2 = 3 then print_line (String.from \"reusable field\") else pure ()").stdout("reusable field\n");
}

#[test]
fn callable_field_environment_lifetimes_work_in_generated_executables() {
    Fixture::new(
        r#"
open Alloc.String (from)
open Core.IO
type Calls<lifetime 'left, lifetime 'right> = {
  repeat: Unit -> I32 + 'left;
  take: FnOnce<Unit, I32> + 'right
}
let build<lifetime 'left, lifetime 'right> (left : &'left I32) (right : &'right I32)
    : Calls<'left, 'right> =
  { repeat = fun _ -> *left; take = fun once _ -> *right }
let main =
  let left = 20i32 in
  let right = 22i32 in
  let calls = build &left &right in
  if calls.repeat () = 20i32 && (calls.repeat ()) + (calls.take ()) = 42i32
  then print_line (String.from "borrowed callable fields") else pure ()
"#,
    )
    .stdout("borrowed callable fields\n");
}

#[test]
fn callable_field_environments_cannot_outlive_local_owners_in_executables() {
    let output = Fixture::new(
        r#"
open Alloc.String (from)
open Core.IO
type Calls<lifetime 'env> = { read: Unit -> I32 + 'env }
let escape<lifetime 'env> (owner : I32) : Calls<'env> =
  let borrowed = &owner in
  { read = fun _ -> *borrowed }
let main =
  let calls = escape 42i32 in
  if calls.read () = 42i32 then print_line (String.from "escaped") else pure ()
"#,
    )
    .compile();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(stderr.contains("error[E0515]"), "{stderr}");
}

#[test]
fn callable_field_environment_lifetimes_require_a_declared_lifetime_and_callable() {
    rejects(
        "type Calls = { call: Unit -> I32 + 'env }",
        "undeclared lifetime `'env`",
    );
    rejects(
        "type Calls<'env> = { call: Unit -> I32 + 'env }",
        "undeclared lifetime `'env`",
    );
    rejects(
        "type Data<lifetime 'env> = { value: I32 + 'env }",
        "an environment lifetime requires a callable record field",
    );
}

#[test]
fn malformed_record_syntax_and_field_assignment_are_rejected() {
    for source in [
        "type R = { value I32 }",
        "type R = { value: I32",
        "type R = { pub: I32 }",
        "type R<lifetime 'env> = { call: Unit -> I32 + I32 }",
        "let r = { value 1 }",
        "let r = { value = 1",
        "let r = { base value = 1 }",
        "let update = r.value <- 2",
        "let read r = match r with | { value x } -> x",
    ] {
        assert!(aremc::parser::parse(source).is_err(), "{source}");
    }
}

#[test]
fn library_backend_reports_its_borrowed_field_limit_before_creating_output() {
    let fixture = Fixture::new("unopen Core.Prelude\npub type R = { value: &String }");
    fixture.check().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_aremc"))
        .arg("--emit-rust")
        .arg(fixture.root.join("Main.arem"))
        .arg("-o")
        .arg(fixture.root.join("output.rs"))
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("borrowed record fields"));
    assert!(!fixture.root.join("output.rs").exists());
    assert!(output.stdout.is_empty());
}

#[test]
fn inferred_updates_constrain_the_base_and_use_result_context() {
    let checked = aremc::check(&format!(
        "{RECORD}let update record = {{ record with data = 42 }}"
    ))
    .unwrap();
    assert_eq!(
        checked.bindings[0].to_string(),
        "update : Standalone.Record<I32> -> Standalone.Record<I32>"
    );
    rejects(
        &format!("{RECORD}let update record = {{ record with data = 42 }}\nlet bad = update true"),
        "type mismatch",
    );
    let checked = aremc::check("type A = { value: I32 }\ntype B = { value: I32 }\nlet update record : A = { record with value = 42 }").unwrap();
    assert_eq!(
        checked.bindings[0].to_string(),
        "update : Standalone.A -> Standalone.A"
    );
    Fixture::new(&format!("{RECORD}open Alloc.String (from)\nopen Core.IO\nlet update record = {{ record with data = 42 }}\nlet result = update {{ name = String.from \"inferred update\"; data = 1 }}\nlet main = if result.data = 42 then print_line result.name else pure ()")).stdout("inferred update\n");
}
