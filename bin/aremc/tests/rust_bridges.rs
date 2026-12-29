use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
mod support;

static NEXT: AtomicU64 = AtomicU64::new(0);

#[test]
fn contextual_consuming_callable_inference_compiles_and_runs() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nlet invoke : FnOnce<FnOnce<I32, I32>, I32> = fun once action -> action 41\nlet accept (run : FnOnce<FnOnce<I32, I32>, I32>) = run (fun once value -> value + 1)\nlet main = if accept invoke = 42 then print_line (String.from \"contextual\") else pure ()").stdout("contextual\n");
}

#[test]
fn imported_trait_signatures_supply_consuming_method_parameter_types() {
    let mut fixture = Fixture::new(
        "open Alloc.String (from)\nopen Core.IO\nopen Runner\nimpl Run for I32 { let run action = action 41 }\nlet main = if Run.run (fun once (value : I32) -> value + 1) = 42 then print_line (String.from \"method context\") else pure ()",
    );
    fixture.write(
        "Runner.arem",
        "pub trait Run { let run : FnOnce<Self, Self> -> Self }",
    );
    fixture.stdout("method context\n");
}

#[test]
fn contextually_typed_consuming_callables_still_obey_native_moves() {
    let output = Fixture::new("open Alloc.String (from)\nopen Core.IO\nlet invoke : FnOnce<FnOnce<Unit, String>, String> = fun once action -> let first = action () in action ()\nlet main = print_line (invoke (fun once _ -> (String.from \"owned\")))").compile();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("moved"));
}

#[test]
fn callable_context_errors_do_not_create_cli_output() {
    let mut fixture = Fixture::new("let wrong : FnOnce<I32, I32> = fun value -> value");
    for mode in ["--emit-rust", "--emit-rust-bin"] {
        let path = fixture.root.join(format!("{mode}.rs"));
        fixture.files.insert(path.clone());
        let output = Command::new(env!("CARGO_BIN_EXE_aremc"))
            .arg(mode)
            .arg(fixture.root.join("Main.arem"))
            .arg("-o")
            .arg(&path)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1));
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("type mismatch"), "{stderr}");
        assert!(stderr.contains("Main.arem:"), "{stderr}");
        assert!(!path.exists());
        assert!(output.stdout.is_empty());
    }
}

#[test]
fn pure_foreign_macros_expand_with_strict_arguments() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nforeign pure macro assert_eq = rust \"core::assert_eq\"\nlet main = let unused = (assert_eq (String.from \"bridge\") (String.from \"bridge\") : Unit) in print_line (String.from \"pure macro\")").stdout("pure macro\n");
}

#[test]
fn macro_arguments_bind_in_source_order() {
    let mut fixture = Fixture::new(
        r#"
open Core.IO
open Std.IO (print_line_or_panic)
foreign pure macro assert_eq = rust "core::assert_eq"
let traced (label : Str) =
  unsafe_perform_io (let* () = print_line_or_panic label in pure 42)
let main =
  let () = (assert_eq (traced "first") (traced "second") : Unit) in
  pure ()
"#,
    );
    let rust = fixture.emit();
    assert!(
        rust.contains("core::assert_eq!(__macro_0, __macro_1)"),
        "{rust}"
    );
    fixture.stdout("first\nsecond\n");
}

#[test]
fn executable_format_and_println_receive_rust_string_literals() {
    let mut fixture = Fixture::new(
        r#"
open Core.IO
foreign pure macro format = rust "std::format"
foreign safe macro println = rust "std::println"
let main =
  let message = (format ("λ \"{}\" {{ok}}" : Str) 42 : String) in
  let () = (println "formatted:\n{}" message : Unit) in
  pure ()
"#,
    );
    let rust = fixture.emit();
    assert!(
        rust.contains(r#"std::format!("λ \"{}\" {{ok}}", __macro_1)"#),
        "{rust}"
    );
    assert!(
        rust.contains(r#"std::println!("formatted:\n{}", __macro_1)"#),
        "{rust}"
    );
    fixture.stdout("formatted:\nλ \"42\" {ok}\n");
}

#[test]
fn unsafe_foreign_macros_expand_inside_unsafe_blocks() {
    let mut fixture = Fixture::new(
        "open Alloc.String (from)\nopen Core.IO\nforeign unsafe macro assert_eq = rust \"core::assert_eq\"\nlet main = let unused = (assert_eq (String.from \"bridge\") (String.from \"bridge\") : Unit) in print_line (String.from \"unsafe macro\")",
    );
    let rust = fixture.emit();
    assert!(
        rust.contains("#[allow(unused_unsafe)] unsafe { core::assert_eq!(__macro_0, __macro_1) }"),
        "{rust}"
    );
    fixture.stdout("unsafe macro\n");
}

#[test]
fn callable_example_compiles_and_runs() {
    Fixture::new(include_str!("../../../examples/Callables.arem")).stdout("callable context\n");
}

struct Fixture {
    root: PathBuf,
    files: BTreeSet<PathBuf>,
}
impl Fixture {
    fn new(source: &str) -> Self {
        let parent =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/aremc-rust-bridge-tests");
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
    fn write(&mut self, name: &str, text: &str) {
        let path = self.root.join(name);
        fs::write(&path, support::hosted_source(text).as_bytes()).unwrap();
        self.files.insert(path);
    }
    fn emit(&self) -> String {
        let checked = aremc::project::check_file(&self.root.join("Main.arem"), None).unwrap();
        aremc::executable::emit_rust_bin(&checked).unwrap()
    }
    fn compile(&mut self) -> Output {
        self.write("generated.rs", &self.emit());
        self.files.insert(self.root.join("program"));
        Command::new("rustc")
            .args(["--edition=2024", "-Dwarnings", "-C", "overflow-checks=off"])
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
            self.emit()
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
        for path in &self.files {
            let _ = fs::remove_file(path);
        }
        let _ = fs::remove_dir(&self.root);
    }
}

#[test]
fn generic_method_dispatch_and_associated_outputs_execute() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\ntrait Combine { type Output; let combine : Self -> Self -> Output }\nimpl Combine for I32 { type Output = Bool; let combine x y = x < y }\nimpl Combine for Bool { type Output = String; let combine _ _ = (String.from \"generic\") }\nlet combine x y = Combine.combine x y\nlet main = if combine 1i32 2 then print_line (combine true false) else pure ()").stdout("generic\n");
}

#[test]
fn parameterized_rust_arithmetic_trait_calls_execute() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\npub pure foreign trait Add<'rhs> = rust \"core::ops::Add\" { type Output; let add : Self -> 'rhs -> Output }\nforeign impl Add<I32> for I32 { type Output = I32 }\nforeign impl Add<F64> for F64 { type Output = F64 }\nlet add<'a: Add<'b>, 'b> (left : 'a) (right : 'b) : Add.Output<'a, 'b> = Add.add left right\nlet main = if add 20i32 22 = 42 && add 1.0f64 0.5 = 1.5 then print_line (String.from \"Rust Add\") else pure ()").stdout("Rust Add\n");
}

#[test]
fn shared_string_borrows_and_method_renames_execute() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\npure foreign trait PartialOrd<'rhs> = rust \"core::cmp::PartialOrd\" { let less : &Self -> &'rhs -> Bool = rust \"lt\" }\nforeign impl PartialOrd<String> for String {}\nlet less left right = PartialOrd.less &left &right\nlet main = if less (String.from \"a\") (String.from \"b\") then print_line (String.from \"borrowed\") else pure ()").stdout("borrowed\n");
}

#[test]
fn static_methods_and_explicit_trait_parameters_execute() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\npure foreign trait From<'source> = rust \"core::convert::From\" { let from : 'source -> Self }\nforeign impl From<I32> for I64 {}\npure foreign trait Default = rust \"core::default::Default\" { let default : Unit -> Self }\nforeign impl Default for I32 {}\nlet convert<'a: From<'b>, 'b> (value : 'b) : 'a = From.from value\nlet converted : I64 = convert 42i32\nlet zero : I32 = Default.default ()\nlet main = if converted = 42i64 && zero = 0i32 then print_line (String.from \"static\") else pure ()").stdout("static\n");
}

#[test]
fn owned_values_and_io_actions_are_consumed_without_hidden_clones() {
    for source in [
        "open Alloc.String (from)\nopen Core.IO\nlet text = (String.from \"owned\")\nlet main = let* _ = print_line text in print_line text",
        "open Alloc.String (from)\nopen Core.IO\nlet action = print_line (String.from \"once\")\nlet main = let* _ = action in action",
    ] {
        let mut fixture = Fixture::new(source);
        let output = fixture.compile();
        assert!(!output.status.success());
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("moved"),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn consuming_closures_move_captures_and_shared_references_reuse_values() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nlet text = (String.from \"owned\")\nlet take = fun once (_ : Unit) -> text\nlet main = print_line (take ())").stdout("owned\n");
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nlet read (value : &I32) = *value\nlet number = 42i32\nlet main = if read &number = 42 && read &number = 42 then print_line (String.from \"references\") else pure ()").stdout("references\n");
}

#[test]
fn explicit_clone_bridge_allows_owned_string_reuse() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\npure foreign trait Clone = rust \"core::clone::Clone\" { let clone : &Self -> Self }\nforeign impl Clone for String {}\nlet text = (String.from \"explicit clone\")\nlet main = let* _ = print_line (Clone.clone &text) in print_line text").stdout("explicit clone\nexplicit clone\n");
}

#[test]
fn bundled_bridges_handle_consuming_partial_applications_and_borrows() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nopen Core.Clone\nopen Core.Ops\nopen Core.Cmp.Ord\nopen Core.Cmp.PartialOrd\nlet text = (String.from \"owned\")\nlet add_two : FnOnce<I32, I32> = add 2i32\nlet main = if add_two 40 = 42 && lt &1.0f64 &2.0f64 then let* _ = print_line (clone &text) in print_line (min text (String.from \"z\")) else pure ()").stdout("owned\nowned\n");
}

#[test]
fn function_templates_do_not_borrow_unrelated_moved_values() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nlet first = (String.from \"first\")\nlet second = (String.from \"second\")\nlet identity value = value\nlet main = let* _ = print_line (identity first) in print_line (identity second)").stdout("first\nsecond\n");
}

#[test]
fn borrowed_option_and_result_inspection_preserves_owned_payloads() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nopen Core.Option\nopen Core.Result\nlet option = Some (String.from \"option\")\nlet result : Result<String, String> = Ok (String.from \"result\")\nlet main = if is_some &option && is_ok &result then let* _ = print_line (Core.Option.unwrap_or option (String.from \"none\")) in print_line (Core.Result.unwrap_or result (String.from \"error\")) else pure ()").stdout("option\nresult\n");
}

#[test]
fn unused_invalid_rust_evidence_and_associated_types_are_rejected_by_rustc() {
    for source in [
        "open Core.IO\npure foreign trait Clone = rust \"core::clone::Clone\" { let clone : &Self -> Self }\nforeign type Error = rust \"std::io::Error\"\nforeign impl Clone for Error {}\nlet main = pure ()",
        "open Core.IO\npure foreign trait Add<'rhs> = rust \"core::ops::Add\" { type Output; let add : Self -> FnOnce<'rhs, Output> }\nforeign impl Add<I32> for I32 { type Output = Bool }\nlet main = pure ()",
    ] {
        let output = Fixture::new(source).compile();
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("error"));
    }
}

#[test]
fn borrowed_values_cannot_escape_their_owner() {
    let output = Fixture::new("open Alloc.String (from)\nopen Core.IO\nlet escape (_ : Unit) : &String = let text = (String.from \"local\") in &text\nlet escaped = escape ()\nlet main = pure ()").compile();
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("E0515"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn generic_associated_function_outputs_normalize_during_dispatch() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\ntrait Map { type Mapped<'a, 'b>; let map : Self -> 'a -> 'b -> Mapped<'a, 'b> }\nimpl Map for Bool { type Mapped<'a, 'b> = FnOnce<'a, 'b>; let map _ first second = fun once ignored -> second }\nlet mapped value first second = Map.map value first second\nlet main = print_line (mapped true 1u8 (String.from \"generic GAT\") 2u8)").stdout("generic GAT\n");
}

#[test]
fn unsupported_bridge_results_and_total_float_ordering_have_diagnostics() {
    for (source, message) in [
        (
            "pure foreign trait Bad = rust \"core::clone::Clone\" { let clone : Self -> FnOnce<Unit, &Self> }",
            "borrowed Rust bridge results",
        ),
        (
            "pure foreign trait Bad = rust \"core::clone::Clone\" { type Item<'a>; let clone : Self -> Self }",
            "foreign generic associated types",
        ),
        (
            "open Core.Cmp.Ord\nlet bad = min 1.0f64 2.0f64",
            "implementation",
        ),
    ] {
        let fixture = Fixture::new(source);
        let error = aremc::project::check_file(&fixture.root.join("Main.arem"), None).unwrap_err();
        assert!(error.to_string().contains(message), "{error}");
    }
}
