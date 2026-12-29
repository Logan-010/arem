use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
mod support;

use aremc::project::check_file;

static NEXT: AtomicU64 = AtomicU64::new(0);

struct Fixture {
    root: PathBuf,
    files: Vec<PathBuf>,
}

impl Fixture {
    fn new(source: &str) -> Self {
        let parent =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/aremc-algebraic-tests");
        fs::create_dir_all(&parent).unwrap();
        let root = parent.join(format!(
            "{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let mut fixture = Self {
            root,
            files: Vec::new(),
        };
        fixture.write("Main.arem", source);
        fixture
    }

    fn write(&mut self, name: &str, source: &str) {
        let path = self.root.join(name);
        fs::write(&path, support::hosted_source(source).as_bytes()).unwrap();
        self.files.push(path);
    }

    fn check(&self) -> Result<aremc::project::CheckedProject, aremc::project::ProjectError> {
        check_file(&self.root.join("Main.arem"), None)
    }

    fn stdout(&mut self, expected: &str) {
        let project = self.check().unwrap();
        let code = aremc::executable::emit_rust_bin(&project).unwrap();
        self.write("generated.rs", &code);
        let program = self.root.join("program");
        self.files.push(program.clone());
        let output = Command::new("rustc")
            .args(["--edition=2024", "-Dwarnings"])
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
        for file in &self.files {
            let _ = fs::remove_file(file);
        }
        let _ = fs::remove_dir(&self.root);
    }
}

#[test]
fn variants_and_exhaustive_matches_infer_polymorphic_types() {
    let project = Fixture::new("type Choice<'a, 'b> = First of 'a | Second of 'b | Neither\nlet first x = First x\nlet fold left right empty value = match value with | First x -> left x | Second y -> right y | Neither -> empty").check().unwrap();
    let types: Vec<_> = project
        .entry()
        .bindings
        .iter()
        .map(|binding| binding.ty.to_string())
        .collect();
    assert_eq!(
        types,
        [
            "'a -> Main.Choice<'a, 'b>",
            "('a -> 'b) -> ('c -> 'b) -> 'b -> Main.Choice<'a, 'c> -> 'b"
        ]
    );
}

#[test]
fn nullary_payload_and_catch_all_arms_execute_as_typed_rust() {
    Fixture::new(
        r#"
open Alloc.String (from)
open Core.IO
type Choice<'a> = Empty | Full of 'a | Other
let describe choice = match choice with | Full text -> text | _ -> (String.from "empty")
let keep choice = match choice with | original -> original
let main =
  let* _ = print_line (describe (Full (String.from "full"))) in
  let* _ = print_line (describe (keep (Empty : Choice<String>))) in
  print_line (describe (Other : Choice<String>))
"#,
    )
    .stdout("full\nempty\nempty\n");
}

#[test]
fn option_and_result_helpers_compile_and_execute() {
    Fixture::new(r#"
open Alloc.String (from)
open Core.IO
open Core.Option (Option, Option (Some, None))
open Core.Result (Result, Result (Ok, Err))
let append_bang value = if value = 1 then (String.from "one") else (String.from "other")
let success (_ : Unit) : Result<I32, String> = Ok 1
let failure (_ : Unit) : Result<I32, String> = Err (String.from "failure")
let main =
  let* _ = print_line (Core.Option.unwrap_or (Core.Option.map append_bang (Some 1)) (String.from "absent")) in
  let* _ = print_line (Core.Option.unwrap_or (Core.Option.and_then (Some (String.from "bound")) (fun x -> Some x)) (String.from "absent")) in
  let* _ = print_line (Core.Option.unwrap_or (None : Option<String>) (String.from "none")) in
  let* _ = print_line (Core.Result.unwrap_or (Core.Result.map append_bang (success ())) (String.from "bad")) in
  let* _ = print_line (Core.Result.unwrap_or (Core.Result.and_then (success ()) (fun _ -> Ok (String.from "bound result"))) (String.from "bad")) in
  let* _ = print_line (match Core.Result.map_err (fun _ -> (String.from "mapped error")) (failure ()) with | Ok _ -> (String.from "bad") | Err e -> e) in
  let present = Some 1 in
  let absent : Option<I32> = None in
  let ok = success () in
  let err = failure () in
  if Core.Option.is_some &present && Core.Option.is_none &absent && Core.Result.is_ok &ok && Core.Result.is_err &err
  then print_line (String.from "predicates") else pure ()
"#).stdout("one\nbound\nnone\none\nbound result\nmapped error\npredicates\n");
}

#[test]
fn matching_evaluates_the_scrutinee_once_and_only_the_selected_arm() {
    Fixture::new(
        r#"
open Alloc.String (from)
open Core.IO
open Core.Option
let observe value = unsafe_perform_io (let* _ = print_line (String.from "scrutinee") in pure value)
let main = match observe (Some (String.from "chosen")) with
| None -> print_line (String.from "wrong")
| Some value -> print_line value
"#,
    )
    .stdout("scrutinee\nchosen\n");
}

#[test]
fn patterns_bind_locally_and_closures_retain_payload_values() {
    Fixture::new(
        r#"
open Alloc.String (from)
open Core.IO
open Core.Option
let text = (String.from "outer")
let make option = match option with | None -> fun once _ -> (String.from "none") | Some text -> fun once _ -> text
let saved : FnOnce<Unit, String> = make (Some (String.from "captured"))
let main = let* _ = print_line (saved ()) in print_line text
"#,
    )
    .stdout("captured\nouter\n");
    let error = Fixture::new(
        "open Core.Option\nlet f option = match option with | Some value -> value | None -> value",
    )
    .check()
    .unwrap_err();
    assert!(error.to_string().contains("unbound value `value`"));
}

#[test]
fn matching_diagnoses_coverage_arity_and_type_errors() {
    for (source, expected) in [
        (
            "let f x = match x with | Some value -> value",
            "non-exhaustive match: missing None",
        ),
        (
            "let f x = match x with | Some _ -> 1 | Some _ -> 2 | None -> 0",
            "unreachable match arm",
        ),
        (
            "let f x = match x with | _ -> 1 | Some _ -> 2",
            "unreachable match arm",
        ),
        (
            "let f x = match x with | Some _ -> 1 | None -> 0 | _ -> 2",
            "unreachable match arm",
        ),
        (
            "let f x = match x with | Some -> 1 | None -> 0",
            "requires a payload",
        ),
        (
            "let f x = match x with | None value -> 1 | Some _ -> 0",
            "takes no payload",
        ),
        (
            "let f x = match x with | Some _ -> 1 | None -> true",
            "type mismatch",
        ),
        (
            "let f x = match x with | Some (_ : Bool) -> 1 | None -> 0\nlet y = f (Some 42)",
            "type mismatch",
        ),
        (
            "type Other = Other\nlet f x = match x with | Some _ -> 1 | Other -> 0",
            "type mismatch",
        ),
        (
            "let f x = match x with | Missing -> 1",
            "unknown or private constructor",
        ),
    ] {
        let fixture = Fixture::new(&format!("open Core.Option\n{source}"));
        let error = fixture.check().unwrap_err();
        assert!(error.to_string().contains(expected), "{source}\n{error}");
        assert!(error.diagnostic.span.end > error.diagnostic.span.start);
    }
}

#[test]
fn declarations_reject_duplicate_recursive_and_undeclared_variants() {
    for (source, expected) in [
        ("type Bad = Same | Same", "duplicate constructor"),
        ("type One = Same\ntype Two = Same", "duplicate constructor"),
        (
            "type One = Same\nlet Same = 1\ntype Two = Same",
            "duplicate constructor",
        ),
        (
            "type Bad<'a> = Fine of 'a | Bad of Bad<Bad<'a>>",
            "type-changing recursive arguments",
        ),
        (
            "type Bad<'a> = Fine of 'a | Bad of 'b",
            "undeclared type variable",
        ),
        (
            "pub type Bad = Fine | Bad of Secret\ntype Secret = Secret",
            "unknown type",
        ),
        (
            "type Secret = Secret\npub type Bad = Fine | Bad of Secret",
            "public interface exposes private type",
        ),
    ] {
        let error = Fixture::new(source).check().unwrap_err();
        assert!(error.to_string().contains(expected), "{source}\n{error}");
    }
}

#[test]
fn selective_result_constructors_do_not_import_the_type() {
    Fixture::new("open Core.Result (Result (Ok, Err))\nlet f x = match x with | Ok value -> value | Err _ -> 0").check().unwrap();
    let error =
        Fixture::new("open Core.Result (Result (Ok, Err))\nlet f (x : Result<I32, String>) = x")
            .check()
            .unwrap_err();
    assert!(error.to_string().contains("unknown type `Result`"));
    let error = Fixture::new("open Core.Result (Result)\nlet x : Result<I32, String> = Ok 1")
        .check()
        .unwrap_err();
    assert!(error.to_string().contains("unbound value `Ok`"));
}

#[test]
fn unopen_hides_individual_variants_but_keeps_qualified_matching() {
    Fixture::new(
        r#"
open Alloc.String (from)
open Core.IO
open Core.Result (Result, Result (Ok, Err))
unopen Core.Result (Result (Err))
let value : Result<String, String> = Core.Result.Err (String.from "qualified")
let render result = match result with | Ok text -> text | Core.Result.Err text -> text
unopen Core.Result (Result)
let main = print_line (render value)
"#,
    )
    .stdout("qualified\n");
    let error = Fixture::new("open Core.Result\nunopen Core.Result (Result (Err))\nlet f x = match x with | Ok value -> value | Err _ -> 0").check().unwrap_err();
    assert!(
        error
            .to_string()
            .contains("unknown or private constructor `Err`")
    );

    Fixture::new("open Core.Result\nunopen Core.Result (Result (Ok, Err))\nlet f (value : Result<I32, String>) = match value with | Core.Result.Ok number -> number | Core.Result.Err _ -> 0")
        .check().unwrap();
}

#[test]
fn private_and_opaque_algebraic_constructors_stay_hidden() {
    for declaration in [
        "type Hidden<'a> = Left of 'a | Right",
        "pub opaque type Hidden<'a> = Left of 'a | Right",
    ] {
        for source in [
            "open Library (Hidden (Left))",
            "open Library\nlet f x = match x with | Library.Left value -> value | _ -> 0",
        ] {
            let mut fixture = Fixture::new(source);
            fixture.write("Library.arem", declaration);
            assert!(fixture.check().is_err(), "{declaration}\n{source}");
        }
    }
    let mut fixture = Fixture::new(
        "open Alloc.String (from)\nopen Core.IO\nopen Library (Hidden, make, reveal)\nlet main = print_line (reveal (make (String.from \"opaque\")))",
    );
    fixture.write("Library.arem", "open Alloc.String (from)\npub opaque type Hidden<'a> = Left of 'a | Right\npub let make x = Left x\npub let reveal x = match x with | Left value -> value | Right -> (String.from \"empty\")");
    fixture.stdout("opaque\n");
}

#[test]
fn nullary_markers_and_lowercase_constructors_remain_matchable() {
    Fixture::new(
        r#"
open Alloc.String (from)
open Core.IO
type Marker = Marker
type Switch = off | on
let describe switch = match switch with | off -> (String.from "off") | on -> (String.from "on")
let main = match Marker with | Marker -> print_line (describe on)
"#,
    )
    .stdout("on\n");
    let error = Fixture::new("type Switch = off | on\nlet f x = match x with | off -> 0")
        .check()
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("non-exhaustive match: missing on")
    );
}

#[test]
fn constructor_aliases_cannot_be_used_as_patterns() {
    let error = Fixture::new("open Core.Option\nlet Build x = Some x\nlet f x = match x with | Build value -> value | None -> 0").check().unwrap_err();
    assert!(
        error
            .to_string()
            .contains("pattern name is not a constructor")
    );
}

#[test]
fn catch_all_bindings_support_inference_and_underscore_prefixed_names() {
    let project = Fixture::new("open Alloc.String (from)\nlet identity value = match value with | _original -> _original\nlet number = identity 42\nlet text = identity (String.from \"text\")").check().unwrap();
    let types: Vec<_> = project
        .entry()
        .bindings
        .iter()
        .map(|binding| binding.ty.to_string())
        .collect();
    assert_eq!(types, ["'a -> 'a", "I32", "String"]);
}

#[test]
fn nested_matches_use_explicit_grouping_and_borrowed_values_remain_reusable() {
    Fixture::new(
        r#"
open Alloc.String (from)
open Core.IO
open Core.Option
open Core.Clone
let nested : Option<Option<String>> = Some (Some (String.from "nested"))
let render (outer : &Option<Option<String>>) = match outer with
| Some inner -> (match inner with | Some text -> clone text | None -> (String.from "inner none"))
| None -> (String.from "outer none")
let main = let* _ = print_line (render &nested) in print_line (render &nested)
"#,
    )
    .stdout("nested\nnested\n");
}

#[test]
fn constructor_functions_and_function_payloads_keep_native_types() {
    Fixture::new(
        r#"
open Alloc.String (from)
open Core.IO
open Core.Option
let build constructor value = constructor value
let apply option = match option with | Some f -> f (String.from "payload") | None -> (String.from "none")
let main = print_line (apply (build Some (fun value -> value)))
"#,
    )
    .stdout("payload\n");
}

#[test]
fn result_example_compiles_and_runs() {
    Fixture::new(include_str!("../../../examples/Result.arem")).stdout("the answer\nno answer\n");
}

#[test]
fn nested_patterns_and_guards_compile_to_native_matches() {
    Fixture::new(
        r#"
open Alloc.String (from)
open Core.IO
open Core.Option
open Core.Result (Result, Result (Ok, Err))
let describe value = match value with
| Some (Ok number) when number > 0 -> (String.from "positive")
| Some (Ok 0) -> (String.from "zero")
| Some (Ok _) -> (String.from "negative")
| Some (Err message) -> message
| None -> (String.from "absent")
let main =
  let* _ = print_line (describe (Some (Ok 42))) in
  let* _ = print_line (describe (Some (Ok 0))) in
  let* _ = print_line (describe (Some (Ok (-2)))) in
  let* _ = print_line (describe (Some (Err (String.from "error")))) in
  print_line (describe None)
"#,
    )
    .stdout("positive\nzero\nnegative\nerror\nabsent\n");
}

#[test]
fn primitive_literal_patterns_and_finite_enumeration_execute() {
    Fixture::new(
        r#"
open Alloc.String (from)
open Core.IO
let bool_text flag = match flag with | true -> (String.from "true") | false -> (String.from "false")
let unit_text value = match value with | () -> (String.from "unit")
let int_text value = match value with | -42 -> (String.from "negative") | 42 -> (String.from "positive") | _ -> (String.from "other")
let char_text value = match value with | '\n' -> (String.from "newline") | 'λ' -> (String.from "lambda") | _ -> (String.from "other")
let string_text value = match value with | "λ\"\n" -> (String.from "escaped") | "" -> (String.from "empty") | _ -> (String.from "other")
let main = let* _ = print_line (bool_text true) in
  let* _ = print_line (bool_text false) in
  let* _ = print_line (unit_text ()) in
  let* _ = print_line (int_text (-42)) in
  let* _ = print_line (int_text 42) in
  let* _ = print_line (char_text '\n') in
  let* _ = print_line (char_text 'λ') in
  let* _ = print_line (string_text "λ\"\n") in print_line (string_text "")
"#,
    )
    .stdout("true\nfalse\nunit\nnegative\npositive\nnewline\nlambda\nescaped\nempty\n");
}

#[test]
fn coverage_combines_multiple_nested_rows_and_reports_missing_shapes() {
    Fixture::new("open Core.Option\nlet f value = match value with | None -> 0 | Some None -> 1 | Some (Some false) -> 2 | Some (Some true) -> 3").check().unwrap();
    for (source, missing) in [
        (
            "let f value = match value with | None -> 0 | Some (Some true) -> 1",
            "Some None",
        ),
        (
            "let f value = match value with | None -> 0 | Some None -> 1 | Some (Some true) -> 2",
            "Some (Some false)",
        ),
        (
            "let f value = match value with | None -> 0 | Some true -> 1",
            "Some false",
        ),
        (
            "let f value = match value with | None -> 0 | Some 0 -> 1",
            "Some _",
        ),
    ] {
        let error = Fixture::new(&format!("open Core.Option\n{source}"))
            .check()
            .unwrap_err();
        assert!(
            error.to_string().contains(&format!("missing {missing}")),
            "{error}"
        );
    }
}

#[test]
fn structural_coverage_rejects_subsumed_nested_and_literal_arms() {
    for source in [
        "let f value = match value with | Some _ -> 0 | Some true -> 1 | None -> 2",
        "let f value = match value with | Some true -> 0 | Some false -> 1 | Some _ -> 2 | None -> 3",
        "let f value = match value with | Some None -> 0 | Some (Some true) -> 1 | Some (Some false) -> 2 | Some _ -> 3 | None -> 4",
        "let f value = match value with | 1 -> 0 | 1 -> 1 | _ -> 2",
        "let f value = match value with | \"same\" -> 0 | \"same\" -> 1 | _ -> 2",
        "let f value = match value with | true -> 0 | false -> 1 | _ when true -> 2",
    ] {
        let error = Fixture::new(&format!("open Core.Option\n{source}"))
            .check()
            .unwrap_err();
        assert!(
            error.to_string().contains("unreachable match arm"),
            "{source}\n{error}"
        );
    }
}

#[test]
fn alternatives_bind_the_same_names_and_execute() {
    Fixture::new(
        r#"
open Alloc.String (from)
open Core.IO
open Core.Option
let flags value = match value with | None | Some false -> (String.from "off") | Some true -> (String.from "on")
let small n = match n with | 0 | 1 -> (String.from "small") | _ -> (String.from "big")
let grade name = match name with | "a" | "b" -> (String.from "top") | _ -> (String.from "other")
let main =
  let* _ = print_line (flags None) in
  let* _ = print_line (flags (Some false)) in
  let* _ = print_line (flags (Some true)) in
  let* _ = print_line (small 1) in
  let* _ = print_line (small 2) in
  print_line (grade "b")
"#,
    )
    .stdout("off\noff\non\nsmall\nbig\ntop\n");
}

#[test]
fn alternatives_respect_guards_and_share_types_across_alternatives() {
    Fixture::new(
        r#"
open Alloc.String (from)
open Core.IO
open Core.Option
let f value = match value with | None | Some false when true -> (String.from "guard") | Some true -> (String.from "true") | Some false -> (String.from "false") | None -> (String.from "none")
let main =
  let* _ = print_line (f None) in
  let* _ = print_line (f (Some false)) in
  print_line (f (Some true))
"#,
    )
    .stdout("guard\nguard\ntrue\n");
}

#[test]
fn alternatives_diagnose_same_names_unreachable_and_missing_arms() {
    let error =
        Fixture::new("open Core.Option\nlet f value = match value with | Some x | Some y -> 0")
            .check()
            .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("pattern alternatives must bind the same names"),
        "{error}"
    );
    let error =
        Fixture::new("open Core.Option\nlet f value = match value with | None | Some x -> 0")
            .check()
            .unwrap_err();
    assert!(
        error.to_string().contains("alternative 1 also binds `x`"),
        "{error}"
    );
    let error = Fixture::new(
        "open Core.Option\nlet f value = match value with | None | Some _ -> 0 | None -> 1 | Some true -> 2",
    )
    .check()
    .unwrap_err();
    assert!(
        error.to_string().contains("unreachable match arm"),
        "{error}"
    );
    let error =
        Fixture::new("open Core.Option\nlet f value = match value with | None | Some false -> 0")
            .check()
            .unwrap_err();
    assert!(
        error.to_string().contains("non-exhaustive match"),
        "{error}"
    );
}

#[test]
fn aliases_bind_the_whole_value_and_the_inner_names() {
    Fixture::new(
        r#"
open Alloc.String (from)
open Alloc.List
open Core.IO
open Core.Option
let describe choice = match choice with | whole as Some number -> if number = 3 then (String.from "three") else (String.from "not-three") | None -> (String.from "none")
let head (list : List<I32>) = match list with | list as Cons (first, _) -> if first = 5 then (String.from "five") else (String.from "not-five") | Nil -> (String.from "empty")
let main =
  let* _ = print_line (describe (Some 3)) in
  let* _ = print_line (describe (None : Option<I32>)) in
  let* _ = print_line (head (Cons (5, Cons (6, Nil)))) in
  print_line (head Nil)
"#,
    )
    .stdout("three\nnone\nfive\nempty\n");
}

#[test]
fn alias_names_that_resolve_to_constructors_are_rejected() {
    let error = Fixture::new(
        "type Flag = on | off\nlet f value = match value with | on as _ -> 1 | off -> 2",
    )
    .check()
    .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("`on` is a constructor and cannot be bound"),
        "{error}"
    );
    // Uppercase names parse as constructors, so `as` on the left is a parse error.
    let error = Fixture::new(
        "open Core.Option\nlet f value = match value with | None as whole -> whole | Some x -> x",
    )
    .check()
    .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("`as` requires a binding name on the left"),
        "{error}"
    );
}

#[test]
fn guards_do_not_establish_coverage_but_must_be_boolean() {
    for source in [
        "let f value = match value with | _ when true -> 0",
        "let f value = match value with | true when true -> 0 | false -> 1",
        "let f value = match value with | Some _ when true -> 0 | None -> 1",
        "let f value = match value with | () when true -> 0",
    ] {
        let error = Fixture::new(&format!("open Core.Option\n{source}"))
            .check()
            .unwrap_err();
        assert!(
            error.to_string().contains("non-exhaustive match"),
            "{error}"
        );
    }
    let error = Fixture::new(
        "let f value = match value with | number when number -> 0 | _ -> 1\nlet x = f 42",
    )
    .check()
    .unwrap_err();
    assert!(error.to_string().contains("type mismatch"));
    Fixture::new("let f value = match value with | x when false -> x | x when true -> x | x -> x")
        .check()
        .unwrap();
}

#[test]
fn int_string_and_char_patterns_require_catch_all_coverage() {
    for pattern in ["0", "\"text\"", "'x'"] {
        let error = Fixture::new(&format!("let f x = match x with | {pattern} -> 0"))
            .check()
            .unwrap_err();
        assert!(error.to_string().contains("non-exhaustive match"));
    }
}

#[test]
fn guards_evaluate_only_after_structure_and_string_literals_match() {
    Fixture::new(
        r#"
open Alloc.String (from)
open Core.IO
open Core.Option
let observe text = fun once result -> unsafe_perform_io (let* _ = print_line text in pure result)
let subject = observe (String.from "subject once") (Some (String.from "chosen"))
let text = match subject with
| None when observe (String.from "wrong structure") true -> (String.from "wrong")
| Some "other" when observe (String.from "wrong string") true -> (String.from "wrong")
| Some value when observe (String.from "first guard") false -> (String.from "wrong")
| Some value when observe (String.from "second guard") true -> value
| _ -> (String.from "fallback")
let main = print_line text
"#,
    )
    .stdout("subject once\nfirst guard\nsecond guard\nchosen\n");
}

#[test]
fn nested_bindings_preserve_scopes_annotations_and_recursive_captures() {
    Fixture::new(
        r#"
open Alloc.String (from)
open Core.IO
open Core.Option
open Core.Result
let text = (String.from "outer")
let make value = match value with
| Some ((Ok text) : Result<String, I32>) when true ->
  fun once (count : I32) -> (let rec repeat n = if n = 0 then 0 else repeat (n - 1) in let ignored = repeat count in text)
| _ -> fun once (_ : I32) -> (String.from "fallback")
let saved : FnOnce<I32, String> = make (Some (Ok (String.from "captured")))
let main = let* _ = print_line (saved 4) in print_line text
"#,
    )
    .stdout("captured\nouter\n");
    let error = Fixture::new("open Core.Option\nlet f x = match x with | Some value when true -> value | None -> value | _ -> 0").check().unwrap_err();
    assert!(error.to_string().contains("unbound value `value`"));
}

#[test]
fn nested_constructor_resolution_respects_selectors_and_opacity() {
    Fixture::new("open Core.Option (Option (Some, None))\nopen Core.Result (Result (Ok, Err))\nunopen Core.Result (Result (Err))\nlet f value = match value with | Some (Ok number) -> number | Some (Core.Result.Err _) -> 0 | None -> 0").check().unwrap();
    let error = Fixture::new("open Core.Option\nopen Core.Result (Result (Ok))\nlet f value = match value with | Some (Err _) -> 0 | _ -> 1").check().unwrap_err();
    assert!(
        error
            .to_string()
            .contains("unknown or private constructor `Err`")
    );
    let mut fixture = Fixture::new(
        "open Core.Option\nopen Library\nlet f value = match value with | Some (Secret _) -> 0 | _ -> 1",
    );
    fixture.write("Library.arem", "pub opaque type Secret = Secret of I32");
    assert!(
        fixture
            .check()
            .unwrap_err()
            .to_string()
            .contains("unknown or private constructor `Secret`")
    );

    let mut fixture = Fixture::new(
        "open Core.Option\nopen Library (Secret)\nlet f (value : Option<Secret>) = match value with | None -> 0",
    );
    fixture.write(
        "Library.arem",
        "pub opaque type Secret = HiddenRepresentation of I32",
    );
    let error = fixture.check().unwrap_err();
    assert!(error.to_string().contains("missing Some _"));
    assert!(!error.to_string().contains("HiddenRepresentation"));
}

#[test]
fn guards_can_inspect_returned_io_errors() {
    Fixture::new(
        r#"
open Alloc.String (from)
open Core.IO
open Core.Option
open Core.Result
foreign type MissingEnv = rust "std::env::VarError"
foreign read_var : String -> IO<Result<String, MissingEnv>> = rust "std::env::var"
let main = match Some (String.from "value") with
  | Some _ when is_err &(unsafe_perform_io (read_var (String.from "="))) -> print_line (String.from "guard saw error")
  | _ -> pure ()
"#,
    )
    .stdout("guard saw error\n");
}

#[test]
fn richer_patterns_example_compiles_and_runs() {
    Fixture::new(include_str!("../../../examples/Patterns.arem")).stdout("positive\n");
}

#[test]
fn guards_in_deferred_actions_run_only_on_execution_and_repeat_when_rebuilt() {
    Fixture::new(
        r#"
open Alloc.String (from)
open Core.IO
open Core.Option
let observe text = fun once result -> unsafe_perform_io (let* _ = print_line text in pure result)
let choose flag = defer (fun once _ -> match Some flag with
  | Some true when observe (String.from "first") false -> ()
  | Some true when observe (String.from "second") true -> unsafe_perform_io (print_line (String.from "body"))
  | _ -> ())
let action (_ : Unit) = choose true
let unused = choose false
let initialized = unsafe_perform_io (print_line (String.from "initialized"))
let main = let* _ = action () in action ()
"#,
    )
    .stdout("initialized\nfirst\nsecond\nbody\nfirst\nsecond\nbody\n");
}
