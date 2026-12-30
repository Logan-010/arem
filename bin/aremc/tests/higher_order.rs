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
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/aremc-higher-order-tests");
        fs::create_dir_all(&parent).unwrap();
        let root = parent.join(format!(
            "{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let mut result = Self {
            root,
            files: BTreeSet::new(),
        };
        result.write("Main.arem", source);
        result
    }
    fn write(&mut self, name: &str, source: &str) {
        let path = self.root.join(name);
        fs::write(&path, support::hosted_source(source).as_bytes()).unwrap();
        self.files.insert(path);
    }
    fn emit(&self) -> Result<String, String> {
        let checked = aremc::project::check_file(&self.root.join("Main.arem"), None)
            .map_err(|error| error.to_string())?;
        aremc::executable::emit_rust_bin(&checked).map_err(|error| error.to_string())
    }
    fn compile(&mut self) -> Output {
        let code = self.emit().unwrap();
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

#[test]
fn polymorphic_function_aliases_specialize_independently() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nlet identity value = value\nlet alias = identity\nlet again = alias\nlet main = if again true && alias 42i32 = 42 then print_line (again (String.from \"aliases\")) else pure ()").stdout("aliases\n");
}

#[test]
fn polymorphic_partial_applications_and_multi_argument_functions_execute() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nlet identity value = value\nlet compose f g value = f (g value)\nlet composed = compose identity identity\nlet flipped first second third = third second first\nlet main = if composed true && composed 42i32 = 42 then print_line (composed (String.from \"composition\")) else pure ()").stdout("composition\n");
}

#[test]
fn local_returned_function_aliases_and_nested_applications_specialize() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nlet identity value = value\nlet apply f value = f value\nlet returned = apply identity\nlet main = let local = returned in if local true then print_line (local (String.from \"local\")) else pure ()").stdout("local\n");
}

#[test]
fn consuming_polymorphic_lambdas_and_multiple_arguments_execute() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nlet choose = fun once first second third -> first\nlet partial = choose (String.from \"owned\")\nlet next = partial true\nlet main = print_line (next 42i32)").stdout("owned\n");
}

#[test]
fn initializer_effects_and_arguments_run_once_in_source_order() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nlet mark text = unsafe_perform_io (print_line text)\nlet create message = let effect = mark (String.from \"factory\") in fun once ignored -> message\nlet saved = create (let effect = mark (String.from \"argument\") in (String.from \"saved\"))\nlet initialized = mark (String.from \"after\")\nlet main = print_line (saved true)").stdout("argument\nfactory\nafter\nsaved\n");
}

#[test]
fn reusable_polymorphic_partial_initialization_is_not_repeated_per_type() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nlet mark text = unsafe_perform_io (print_line text)\nlet apply f = let effect = mark (String.from \"initialize\") in fun value -> f value\nlet identity value = value\nlet reusable = apply identity\nlet main = if reusable true && reusable 42i32 = 42 then print_line (reusable (String.from \"once initialized\")) else pure ()").stdout("initialize\nonce initialized\n");
}

#[test]
fn consuming_polymorphic_bindings_cannot_be_used_twice_even_without_captures() {
    for source in [
        "open Core.IO\nlet identity = fun once value -> value\nlet first = identity true\nlet second = identity 42i32\nlet main = pure ()",
        "open Core.IO\nlet identity = fun once value -> value\nlet moved = identity\nlet first = moved true\nlet second = identity 42i32\nlet main = pure ()",
    ] {
        let output = Fixture::new(source).compile();
        assert!(!output.status.success());
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("moved"),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn consuming_polymorphic_lambdas_capture_owned_values_at_binding_time() {
    let output = Fixture::new("open Alloc.String (from)\nopen Core.IO\nlet text = (String.from \"owned\")\nlet saved = fun once ignored -> text\nlet first = print_line text\nlet main = print_line (saved true)").compile();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("moved"));
}

#[test]
fn imported_polymorphic_aliases_preserve_private_definition_site_captures() {
    let mut fixture = Fixture::new(
        "open Alloc.String (from)\nopen Core.IO\nopen Library\nlet identity value = value\nlet alias = adapt identity\nlet hidden = (String.from \"caller\")\nlet main = if alias true then print_line (alias (String.from \"imported\")) else pure ()",
    );
    fixture.write("Library.arem", "open Alloc.String (from)\nopen Core.IO\nopen Core.Clone\nlet hidden = (String.from \"definition\")\npub let adapt f = let effect = unsafe_perform_io (print_line (clone &hidden)) in fun value -> f value");
    fixture.stdout("definition\nimported\n");
}

#[test]
fn unconstrained_runtime_selected_bindings_need_a_concrete_type() {
    let fixture = Fixture::new(
        "open Core.IO\nlet identity value = value\nlet selected = if true then identity else identity\nlet main = pure ()",
    );
    let error = fixture.emit().unwrap_err();
    assert!(
        error.contains("strict top-level values must have one concrete type"),
        "{error}"
    );
}

#[test]
fn runtime_selected_polymorphic_functions_share_one_concrete_type() {
    for (source, expected) in [
        (
            "open Alloc.String (from)\nopen Core.IO\nlet identity value = value\nlet bump value = value + 1\nlet selected = if true then identity else bump\nlet main = if selected 42i32 = 42i32 then print_line (String.from \"if-selected\") else pure ()",
            "if-selected\n",
        ),
        (
            "open Alloc.String (from)\nopen Core.IO\nlet identity value = value\nlet bump value = value + 1\nlet selected = match false with | true -> identity | false -> bump\nlet main = if selected 42i32 = 43i32 then print_line (String.from \"match-selected\") else pure ()",
            "match-selected\n",
        ),
        (
            "open Alloc.String (from)\nopen Core.IO\nlet identity value = value\nlet bump value = value + 1\nlet selected = if true then (fun once value -> value) else (fun once value -> value + 1)\nlet main = if selected 41i32 = 41i32 then print_line (String.from \"fnonce-selected\") else pure ()",
            "fnonce-selected\n",
        ),
        (
            "open Alloc.String (from)\nopen Core.IO\nlet identity value = value\nlet bump value = value + 1\nlet apply f x = f x\nlet selected = if true then identity else bump\nlet main = if apply selected 5i32 = 5i32 then print_line (String.from \"arg-passing\") else pure ()",
            "arg-passing\n",
        ),
        (
            "open Alloc.String (from)\nopen Core.IO\ntype Holder = Hold of I32 -> I32\nlet identity value = value\nlet bump value = value + 1\nlet holder = Hold (if true then identity else bump)\nlet main = match holder with | Hold run -> if run 5i32 = 5i32 then print_line (String.from \"adt-storage\") else pure ()",
            "adt-storage\n",
        ),
    ] {
        Fixture::new(source).stdout(expected);
    }
}

#[test]
fn runtime_selected_bindings_reject_different_type_uses() {
    for (source, expected) in [
        (
            "open Core.IO\nlet identity value = value\nlet selected = if true then identity else identity\nlet sum1 = selected 1i32\nlet sum2 = selected 2i64\nlet main = pure ()",
            "cannot unify I64 with I32",
        ),
        (
            "open Core.IO\nlet identity value = value\nlet bump value = value + 1\nlet selected = if true then identity else bump\nlet wrong : String -> String = selected\nlet main = pure ()",
            "type mismatch",
        ),
    ] {
        let fixture = Fixture::new(source);
        let error = fixture.emit().unwrap_err();
        assert!(error.contains(expected), "{error}");
    }
}

#[test]
fn local_runtime_selected_bindings_keep_per_use_specialization_rules() {
    // A locally selected callable has one type too.
    let mut fixture = Fixture::new(
        "open Alloc.String (from)\nopen Core.IO\nlet identity value = value\nlet bump value = value + 1\nlet main = let selected = if true then identity else bump in if selected 42i32 = 42i32 then print_line (String.from \"local-selected\") else pure ()",
    );
    fixture.stdout("local-selected\n");
    // A dead local selection is unconstrained, so it must fail type checking.
    let fixture = Fixture::new(
        "open Alloc.String (from)\nopen Core.IO\nlet identity value = value\nlet main = let selected = if true then identity else identity in print_line (String.from \"unused-selection\")",
    );
    let error = fixture.emit().unwrap_err();
    assert!(
        error.contains("runtime-selected local callables must have one concrete type"),
        "{error}"
    );
}

#[test]
fn staged_calls_cannot_move_definition_site_owned_captures_from_reusable_functions() {
    let output = Fixture::new("open Alloc.String (from)\nopen Core.IO\nlet hidden = (String.from \"definition\")\nlet adapt f = let effect = unsafe_perform_io (print_line hidden) in fun value -> f value\nlet identity value = value\nlet alias = adapt identity\nlet main = if alias true then pure () else pure ()").compile();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("cannot move"), "{stderr}");
}

#[test]
fn polymorphic_trait_method_aliases_keep_constraints_and_specialize() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\ntrait Step { let step : Self -> Self }\nimpl Step for Bool { let step value = not value }\nimpl Step for I32 { let step value = value + 1 }\nlet method = Step.step\nlet alias = method\nlet main = if alias false && method 41i32 = 42 then print_line (String.from \"methods\") else pure ()").stdout("methods\n");
}

#[test]
fn constructor_aliases_and_imported_partial_bindings_remain_polymorphic() {
    let mut fixture = Fixture::new(
        "open Alloc.String (from)\nopen Core.IO\nopen Core.Option\nopen Library\nlet some = Some\nlet main = match some (partial true) with | None -> pure () | Some true -> print_line (partial (String.from \"imported partial\")) | Some false -> pure ()",
    );
    fixture.write(
        "Library.arem",
        "let identity value = value\nlet apply f value = f value\npub let partial = apply identity",
    );
    fixture.stdout("imported partial\n");
}

#[test]
fn recursive_polymorphic_partial_applications_specialize_at_multiple_types() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nlet rec repeat count value = if count = 0 then value else repeat (count - 1) value\nlet partial = repeat 3\nlet main = if partial true && partial 42i32 = 42 then print_line (partial (String.from \"recursive partial\")) else pure ()").stdout("recursive partial\n");
}

#[test]
fn unused_polymorphic_initializers_still_run_strict_prefixes() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nlet identity value = value\nlet create f = let effect = unsafe_perform_io (print_line (String.from \"strict unused\")) in fun value -> f value\nlet unused = create identity\nlet main = print_line (String.from \"main\")").stdout("strict unused\nmain\n");
}

#[test]
fn shadowed_bindings_are_not_eagerly_captured_or_moved() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nlet text = (String.from \"outside\")\nlet saved = fun once ignored -> let text = (String.from \"inside\") in text\nlet main = let* _ = print_line text in print_line (saved true)").stdout("outside\ninside\n");
}

#[test]
fn reusable_polymorphic_closures_can_borrow_owned_definition_site_values() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nopen Core.Clone\nlet text = (String.from \"capture\")\nlet factory ignored = fun value -> let effect = unsafe_perform_io (print_line (clone &text)) in value\nlet partial = factory ()\nlet main = if partial true then print_line (partial (String.from \"done\")) else pure ()").stdout("capture\ncapture\ndone\n");
}

#[test]
fn partials_capture_concrete_callable_arguments_once_and_reuse_them() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nlet create f = fun ignored -> f 41i32\nlet saved = create (fun value -> value + 1)\nlet main = if saved true = 42 && saved (String.from \"other type\") = 42 then print_line (String.from \"callable capture\") else pure ()").stdout("callable capture\n");
}

#[test]
fn mixed_reusable_and_consuming_curry_stages_compose_polymorphic_functions() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nlet compose (f : FnOnce<'b, 'c>) = fun once (g : FnOnce<'a, 'b>) -> fun once value -> f (g value)\nlet identity = fun once value -> value\nlet composed = compose identity (fun once value -> value)\nlet main = print_line (composed (String.from \"consuming composition\"))").stdout("consuming composition\n");
}

#[test]
fn passing_a_polymorphic_consuming_callable_moves_its_ownership() {
    let output = Fixture::new("open Alloc.String (from)\nopen Core.IO\nlet apply (f : FnOnce<'a, 'b>) = fun once value -> f value\nlet identity = fun once value -> value\nlet partial = apply identity\nlet first = identity true\nlet main = print_line (partial (String.from \"moved\"))").compile();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("moved"));
}

#[test]
fn reusable_curried_stages_do_not_implicitly_clone_owned_arguments() {
    for source in [
        "open Alloc.String (from)\nopen Core.IO\nlet choose first second = first\nlet saved = choose (String.from \"owned\")\nlet main = print_line (saved true)",
        "open Alloc.String (from)\nopen Core.IO\nlet rec choose first second = if second then first else choose first true\nlet main = print_line (choose (String.from \"owned\") false)",
        "open Alloc.String (from)\nopen Core.IO\nlet choose first second = first\nlet main = let saved : Bool -> String = choose (String.from \"owned\") in print_line (saved true)",
    ] {
        let output = Fixture::new(source).compile();
        assert!(!output.status.success());
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("cannot move") || stderr.contains("E0525"),
            "{stderr}"
        );
    }
}

#[test]
fn local_partial_can_escape_as_a_boxed_callback() {
    Fixture::new(
        r#"
open Alloc.String (from)
open Core.IO
open Core.Function (compose)
let add first second = first + second
let apply (f : I32 -> I32) n = f n
let make (n : I32) : I32 -> I32 = let partial : I32 -> I32 = add n in partial
let compose_and_return (offset : I32) : I32 -> I32 =
  let composed : I32 -> I32 = compose (fun n -> n + offset) (fun n -> n * 2) in composed
let main =
  let partial : I32 -> I32 = add 40 in
  if apply partial 2 = 42 && apply (make 39) 3 = 42 && apply (compose_and_return 2) 20 = 42
    then print_line (String.from "escaped partial") else pure ()
"#,
    )
    .stdout("escaped partial\n");
}

#[test]
fn monomorphic_annotations_still_allow_runtime_function_selection() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nlet identity value = value\nlet selected : I32 -> I32 = if true then identity else identity\nlet main = if selected 42 = 42 then print_line (String.from \"selected\") else pure ()").stdout("selected\n");
}

#[test]
fn higher_order_parameters_stay_monomorphic_per_invocation() {
    let error = aremc::check("let invalid f = let first = f true in f 42i32").unwrap_err();
    assert!(error.message.contains("type mismatch"));
    assert!(aremc::check("let invalid<'a> (value : 'a) : 'a = true").is_err());
}

#[test]
fn unconstrained_runtime_selected_bindings_fail_before_cli_output() {
    let fixture = Fixture::new(
        "open Core.IO\nlet identity value = value\nlet selected = if true then identity else identity\nlet main = pure ()",
    );
    let output = Command::new(env!("CARGO_BIN_EXE_aremc"))
        .arg("--emit-rust-bin")
        .arg(fixture.root.join("Main.arem"))
        .arg("-o")
        .arg(fixture.root.join("output.rs"))
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("strict top-level values must have one concrete type")
    );
    assert!(output.stdout.is_empty());
    assert!(!fixture.root.join("output.rs").exists());
}

#[test]
fn staging_preserves_partial_application_argument_moves_at_initialization() {
    let output = Fixture::new("open Alloc.String (from)\nopen Core.IO\nlet text = (String.from \"owned\")\nlet choose value = fun once ignored -> value\nlet saved = choose text\nlet action = print_line text\nlet main = print_line (saved true)").compile();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("moved"));
}

#[test]
fn higher_order_example_compiles_and_runs() {
    Fixture::new(include_str!("../../../examples/HigherOrder.arem")).stdout("higher order\n");
}

#[test]
fn strict_owned_values_specialize_once_and_do_not_replay_their_initializer() {
    Fixture::new(
        r#"
open Alloc.String (from)
open Core.IO
open Core.Option

let value =
  let ignored = unsafe_perform_io (print_line (String.from "initializer")) in None
let absent = is_none (&value)
let number = unwrap_or value 42i32

let empty (_ : Unit) = None
let other = unwrap_or (empty ()) (String.from "factory stays generic")

let main =
  if absent && number = 42i32 then print_line other else pure ()
"#,
    )
    .stdout("initializer\nfactory stays generic\n");
}

#[test]
fn strict_owned_values_reject_unsupported_generalization_before_emission() {
    for (source, expected) in [
        (
            "open Alloc.String (from)\nopen Core.IO\nopen Core.Option\nlet value = let ignored = unsafe_perform_io (print_line (String.from \"initializer must not run\")) in None\nlet number = unwrap_or value 42i32\nlet text = unwrap_or value (String.from \"different type\")\nlet main = pure ()",
            "type mismatch",
        ),
        (
            "open Alloc.String (from)\nopen Core.Option\nlet incompatible (_ : Unit) = let value = None in let number = unwrap_or value 42i32 in unwrap_or value (String.from \"different type\")",
            "type mismatch",
        ),
        (
            "open Core.Option\npub let value = None",
            "strict top-level values must have one concrete type",
        ),
        (
            "open Core.Option\npub let value<'a> : Option<'a> = None",
            "strict values cannot declare generic parameters",
        ),
    ] {
        let fixture = Fixture::new(source);
        for mode in ["--emit-rust", "--emit-rust-bin"] {
            let output = Command::new(env!("CARGO_BIN_EXE_aremc"))
                .arg(mode)
                .arg(fixture.root.join("Main.arem"))
                .arg("-o")
                .arg(fixture.root.join("output.rs"))
                .output()
                .unwrap();
            assert!(!output.status.success(), "{source}");
            assert!(output.stdout.is_empty());
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(stderr.contains(expected), "{source}\n{stderr}");
            assert!(!fixture.root.join("output.rs").exists());
        }
    }
}

#[test]
fn recursive_polymorphic_initialization_is_diagnosed_without_executing_it() {
    let error = Fixture::new("open Core.IO\nlet rec create (_ : Unit) : 'a -> 'a = create ()\nlet saved = create ()\nlet main = pure ()").emit().unwrap_err();
    assert!(
        error.contains("cannot execute a recursive function"),
        "{error}"
    );
}

#[test]
fn polymorphic_trait_aliases_normalize_associated_outputs_and_partial_methods() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nopen Core.Option\ntrait Wrap { type Wrapped<'a>; let wrap : Self -> 'a -> Wrapped<'a> }\nimpl Wrap for Bool { type Wrapped<'a> = Option<'a>; let wrap _ value = Some value }\nlet method = Wrap.wrap\nlet partial = method true\nlet main = match partial (method false (String.from \"projection\")) with | None -> pure () | Some None -> pure () | Some (Some text) -> print_line text").stdout("projection\n");
}

#[test]
fn polymorphic_callables_specialize_into_concrete_record_fields() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nlet identity value = value\nlet apply f value = f value\nlet polymorphic = apply identity\ntype Callbacks = { call: I32 -> I32 }\nlet callbacks : Callbacks = { call = polymorphic }\nlet main = if callbacks.call 42 = 42 && polymorphic true then print_line (String.from \"record specialization\") else pure ()").stdout("record specialization\n");
}

#[test]
fn staging_reusable_factories_cannot_consume_captured_polymorphic_once_functions() {
    let output = Fixture::new("open Core.IO\nlet once = fun once f -> f\nlet factory f = once f\nlet identity value = value\nlet partial = factory identity\nlet main = if partial true then pure () else pure ()").compile();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("cannot move"), "{stderr}");
}

#[test]
fn generic_io_bind_partials_keep_actions_deferred_and_consuming() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nlet next = bind (print_line (String.from \"first\"))\nlet initialized = unsafe_perform_io (print_line (String.from \"initialized\"))\nlet main = next (fun once _ -> print_line (String.from \"second\"))").stdout("initialized\nfirst\nsecond\n");
}

#[test]
fn arrow_runner_is_reusable_while_each_callback_can_consume_its_capture() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nlet run : FnOnce<String, IO<Unit>> -> IO<Unit> = fun action -> action (String.from \"callback\")\nlet first = (String.from \"first\")\nlet second = (String.from \"second\")\nlet main = let* _ = run (fun once ignored -> print_line first) in run (fun once ignored -> print_line second)").stdout("first\nsecond\n");
}

#[test]
fn core_function_reusable_composition_and_application_preserve_polymorphism() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nopen Core.Function\nlet composed = compose identity identity\nlet applied = apply identity\nlet main = if composed true && composed 42i32 = 42 && applied true then print_line (applied (composed (String.from \"combinators\"))) else pure ()").stdout("combinators\n");
}

#[test]
fn core_function_composition_reuses_concrete_owned_callable_environments() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nopen Core.Function\nlet offset = 1i32\nlet outer = fun (value : I32) -> value + offset\nlet inner = fun (value : I32) -> value * 2\nlet composed : I32 -> I32 = compose outer inner\nlet main = if composed 20 = 41 && composed 21 = 43 then print_line (String.from \"reusable composition\") else pure ()").stdout("reusable composition\n");
}

#[test]
fn core_function_once_combinators_move_owned_values_without_cloning() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nopen Core.Function\nlet text = (String.from \"owned combinators\")\nlet outer = fun once ignored -> text\nlet inner = fun once value -> value\nlet composed = compose_once outer inner\nlet main = print_line (apply_once composed true)").stdout("owned combinators\n");
}

#[test]
fn core_function_constant_and_flip_accept_owned_saved_arguments() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nopen Core.Function\nlet saved = constant (String.from \"constant\")\nlet keep (count : I32) (text : String) = text\nlet flipped = flip keep (String.from \"flipped\")\nlet main = let* _ = print_line (saved true) in print_line (flipped 42)").stdout("constant\nflipped\n");
}

#[test]
fn core_function_borrowed_constants_are_reusable_at_multiple_argument_types() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nopen Core.Clone\nopen Core.Function\nlet text = (String.from \"borrowed constant\")\nlet saved = constant_ref &text\nlet main = let* _ = print_line (clone (saved true)) in print_line (clone (saved 42i32))").stdout("borrowed constant\nborrowed constant\n");
}

#[test]
fn core_function_partial_initialization_preserves_callback_effect_order() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nopen Core.Function\nlet mark text = unsafe_perform_io (print_line text)\nlet create text = let effect = mark text in fun value -> value\nlet composed = compose (create (String.from \"outer construction\")) (create (String.from \"inner construction\"))\nlet initialized = mark (String.from \"initialized\")\nlet main = if composed true then print_line (String.from \"called\") else pure ()").stdout("outer construction\ninner construction\ninitialized\ncalled\n");
}

#[test]
fn consuming_partials_cannot_be_consumed_twice() {
    for source in [
        "open Core.IO\nopen Core.Function\nlet saved = constant 42i32\nlet first = saved true\nlet second = saved ()\nlet main = pure ()",
        "open Core.IO\nopen Core.Function\nlet partial = compose identity\nlet first = partial identity\nlet second = partial identity\nlet main = if first true && second true then pure () else pure ()",
        "open Core.IO\nlet rec repeat = fun once (value : I32) n -> if n = 0 then value else repeat value (n - 1)\nlet main = let saved : FnOnce<I32, I32> = repeat 42 in let first = saved 1 in let second = saved 2 in pure ()",
        "open Core.IO\nopen Core.Function (compose_once)\nlet main = let saved : FnOnce<I32, I32> = compose_once (fun once n -> n + 1) (fun once n -> n * 2) in let first = saved 1 in let second = saved 2 in pure ()",
    ] {
        let output = Fixture::new(source).compile();
        assert!(!output.status.success());
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("moved"),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn inline_captureless_consuming_callback_cannot_be_called_twice() {
    let output = Fixture::new(
        r#"
open Core.IO
let twice (callback : FnOnce<I32, I32>) = callback 1 + callback 2
let result = twice (fun once n -> n + 1)
let main = pure ()
"#,
    )
    .compile();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("moved"), "{stderr}");
}

#[test]
fn forwarding_a_reusable_callback_still_moves_it() {
    let output = Fixture::new(
        r#"
open Core.IO
let invoke value callback = callback value
let twice callback = invoke 1 callback + invoke 2 callback
let result = twice (fun n -> n + 1)
let main = pure ()
"#,
    )
    .compile();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("moved"), "{stderr}");
}

#[test]
fn shadowed_forwarding_target_keeps_the_boxed_callback_path() {
    Fixture::new(
        r#"
open Alloc.String (from)
open Core.IO
let invoke callback = callback 0i32
let outer callback =
  let invoke argument = argument in
  let saved = invoke callback in saved 40i32
let main =
  if outer (fun n -> n + 2) = 42 then print_line (String.from "shadowed") else pure ()
"#,
    )
    .stdout("shadowed\n");
}

#[test]
fn core_function_is_explicitly_opened_and_checks_through_the_normal_pipeline() {
    let error = aremc::check("let value = identity true").unwrap_err();
    assert!(error.message.contains("unbound value `identity`"));
    let checked = aremc::check("open Alloc.String (from)\nopen Core.Function (identity, constant)\nlet value = identity true\nlet saved = constant (String.from \"owned\")").unwrap();
    assert_eq!(checked.bindings[0].to_string(), "value : Bool");
    assert_eq!(
        checked.bindings[1].to_string(),
        "saved : FnOnce<'a, String>"
    );
}

#[test]
fn core_function_example_compiles_and_runs() {
    Fixture::new(include_str!("../../../examples/Function.arem")).stdout("Core.Function\n");
}

#[test]
fn core_function_composes_callback_bodies_in_inner_then_outer_order() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nopen Core.Function\nlet mark text = unsafe_perform_io (print_line text)\nlet outer value = let effect = mark (String.from \"outer\") in value\nlet inner value = let effect = mark (String.from \"inner\") in value\nlet composed = compose outer inner\nlet main = if composed true then print_line (String.from \"result\") else pure ()").stdout("inner\nouter\nresult\n");
}

#[test]
fn core_function_action_building_stays_deferred_and_imported_partials_are_polymorphic() {
    let mut fixture = Fixture::new(
        "open Alloc.String (from)\nopen Core.IO\nopen Library\nlet build = output\nlet first = build (partial (String.from \"first\"))\nlet second = build (String.from \"second\")\nlet initialized = unsafe_perform_io (print_line (String.from \"initialized\"))\nlet main = if partial true then let* _ = first in second else pure ()",
    );
    fixture.write("Library.arem", "open Core.IO\nopen Core.Function\npub let partial = compose identity identity\npub let output = compose identity print_line");
    fixture.stdout("initialized\nfirst\nsecond\n");
}

#[test]
fn core_function_contracts_do_not_coerce_reusable_and_consuming_callbacks() {
    for source in [
        "open Core.Function\nlet invalid = compose (fun once value -> value)",
        "open Core.Function\nlet invalid = compose_once (fun value -> value)",
        "open Core.Function\nlet invalid = apply (fun once value -> value)",
    ] {
        let error = aremc::check(source).unwrap_err();
        assert!(error.message.contains("type mismatch"), "{source}\n{error}");
        assert!(error.message.contains("FnOnce"), "{source}\n{error}");
    }
}

#[test]
fn core_function_borrowed_constants_cannot_escape_their_owner() {
    let output = Fixture::new("open Alloc.String (from)\nopen Core.IO\nopen Core.Clone\nopen Core.Function\nlet escape (_ : Unit) : I32 -> &String = let text = (String.from \"local\") in constant_ref &text\nlet saved = escape ()\nlet main = print_line (clone (saved 42))").compile();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("E0515") || stderr.contains("does not live long enough"),
        "{stderr}"
    );
}
