use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
mod support;

static NEXT: AtomicU64 = AtomicU64::new(0);

fn signatures(source: &str) -> Vec<String> {
    aremc::check(source)
        .unwrap()
        .bindings
        .iter()
        .map(ToString::to_string)
        .collect()
}

struct Fixture {
    root: PathBuf,
}
impl Fixture {
    fn new(source: &str) -> Self {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/aremc-operator-tests")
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
        fs::write(
            self.root.join(name),
            support::hosted_source(source).as_bytes(),
        )
        .unwrap();
    }
    fn checked(&self) -> aremc::project::CheckedProject {
        aremc::project::check_file(&self.root.join("Main.arem"), None).unwrap()
    }
    fn rustc(&self, source: &str, arguments: &[&str], output: &str) -> Output {
        Command::new("rustc")
            .current_dir(&self.root)
            .args(["--edition=2024", "-Dwarnings", source])
            .args(arguments)
            .args(["-o", output])
            .output()
            .unwrap()
    }
    fn library(&self, consumer: &str, no_std: bool) {
        let checked = self.checked();
        let rust = if no_std {
            aremc::codegen::emit_rust_no_std(&checked)
        } else {
            aremc::codegen::emit_rust(&checked)
        }
        .unwrap();
        self.write("generated.rs", &rust);
        succeeds(self.rustc(
            "generated.rs",
            &["--crate-type=rlib", "--crate-name=operators"],
            "liboperators.rlib",
        ));
        self.write("consumer.rs", consumer);
        succeeds(self.rustc(
            "consumer.rs",
            &["--extern", "operators=liboperators.rlib"],
            "consumer",
        ));
        succeeds(Command::new(self.root.join("consumer")).output().unwrap());
    }
    fn executable(&self, expected: &str) {
        self.write(
            "generated.rs",
            &aremc::executable::emit_rust_bin(&self.checked()).unwrap(),
        );
        succeeds(self.rustc("generated.rs", &[], "program"));
        let output = Command::new(self.root.join("program")).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&output.stdout), expected);
        succeeds(output);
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

#[test]
fn arithmetic_infers_independent_operands_and_associated_outputs() {
    assert_eq!(
        signatures("let add left right = left + right\nlet neg value = -value"),
        [
            "add : 'a -> 'b -> Core.Ops.Add.Output<'a, 'b> where 'a: Core.Ops.Add<'b>",
            "neg : 'a -> Core.Ops.Neg.Output<'a> where 'a: Core.Ops.Neg",
        ]
    );
    for (op, name) in [("-", "Sub"), ("*", "Mul"), ("/", "Div")] {
        let checked = aremc::check(&format!("let operation left right = left {op} right")).unwrap();
        assert_eq!(
            checked.bindings[0].predicates[0].trait_name,
            format!("Core.Ops.{name}")
        );
        assert!(
            checked.bindings[0]
                .ty
                .to_string()
                .contains(&format!("{name}.Output"))
        );
    }
}

#[test]
fn ordering_and_equality_use_partial_traits_not_total_order() {
    for op in ["<", ">", "<=", ">=", "=", "<>"] {
        let signature = signatures(&format!("let compare left right = left {op} right")).remove(0);
        let name = if matches!(op, "=" | "<>") {
            "PartialEq"
        } else {
            "PartialOrd"
        };
        assert_eq!(
            signature,
            format!("compare : 'a -> 'b -> Bool where 'a: Core.Cmp.{name}.{name}<'b>")
        );
    }
}

#[test]
fn literals_keep_contextual_widths_and_module_boundary_defaults() {
    let checked = aremc::check("let integer = 1 + 2\nlet float = 1.0 / 2.0\nlet byte : U8 = 1 + 2\nlet weak = 3 * 4\nlet contextual : U16 = weak\nlet increment value = value + 1").unwrap();
    let types = checked
        .bindings
        .iter()
        .map(|binding| binding.ty.to_string())
        .collect::<Vec<_>>();
    assert_eq!(types, ["I32", "F64", "U8", "U16", "U16", "I32 -> I32"]);
    assert!(
        checked
            .bindings
            .iter()
            .all(|binding| binding.predicates.is_empty())
    );
}

#[test]
fn operators_use_canonical_traits_without_opening_names_or_trusting_shadowing() {
    let checked = aremc::check("unopen Core.Prelude\ntrait Add { let add : Self -> Self }\nlet add left right = left + right").unwrap();
    assert_eq!(checked.bindings[0].predicates[0].trait_name, "Core.Ops.Add");
    assert!(aremc::check("unopen Core.Prelude\nlet value = Add.add 1i32 2i32").is_err());
}

#[test]
fn explicit_operator_bounds_are_checked_universally() {
    let checked = aremc::check("open Core.Ops (Add)\nlet add<'a: Add<'b>, 'b> (left : 'a) (right : 'b) : Add.Output<'a, 'b> = left + right").unwrap();
    assert_eq!(checked.bindings[0].predicates.len(), 1);
    for source in [
        "let bad<'a, 'b> (left : 'a) (right : 'b) = left + right",
        "open Core.Ops (Sub)\nlet bad<'a: Sub<'a>> (left : 'a) (right : 'a) = left + right",
    ] {
        let error = aremc::check(source).unwrap_err();
        assert!(error.message.contains("undeclared trait bound"), "{error}");
    }
}

#[test]
fn explicit_associated_outputs_are_checked_at_definitions_and_calls() {
    let checked = aremc::check(
        "open Core.Ops (Add)\n\
         let add<'a: Add<'b, Output = 'out>, 'b, 'out> (x : 'a) (y : 'b) : 'out = x + y",
    )
    .unwrap();
    assert_eq!(
        checked.bindings[0].to_string(),
        "add : 'a -> 'b -> 'c where 'a: Core.Ops.Add<'b, Output = 'c>"
    );
    for (source, expected) in [
        (
            "let bad<'a: Add<'a, Missing = 'a>> (x : 'a) = x",
            "has no associated type `Missing`",
        ),
        (
            "let bad<'a: Add<'a, Output = 'a, Output = I32>> (x : 'a) = x",
            "duplicate associated type equality `Output`",
        ),
        (
            "let bad<'a: Add<'a, Output = 'b>> (x : 'a) = x",
            "undeclared type parameter in trait bound",
        ),
        (
            "let bad<'a: Add<'a, Output = 'a>> (x : 'a) : I32 = x + x",
            "cannot specialize",
        ),
        (
            "let add<'a: Add<'a, Output = I32>> (x : 'a) = x + x\nlet bad = add 1u8",
            "type mismatch",
        ),
        (
            "let add<'a: Add<'a, Output = 'a>> (x : 'a) = x + x\n\
             let bad<'a: Add<'a>> (x : 'a) = add x",
            "cannot prove associated type equality",
        ),
    ] {
        let error = aremc::check(&format!("open Core.Ops (Add)\n{source}")).unwrap_err();
        assert!(error.message.contains(expected), "{source}\n{error}");
    }
}

#[test]
fn explicit_associated_outputs_survive_imports_in_both_backends() {
    let fixture =
        Fixture::new("open Math\npub let add x y = Math.add x y\npub let negate x = Math.negate x");
    fixture.write(
        "Math.arem",
        "open Core.Ops (Add, Neg)\n\
         pub let add<'a: Add<'b, Output = 'out>, 'b, 'out> (x : 'a) (y : 'b) : 'out = x + y\n\
         pub let negate<'a: Neg<Output = 'out>, 'out> (x : 'a) : 'out = -x",
    );
    fixture.library(
        r#"
struct Left;
struct Right(String);
impl core::ops::Add<Right> for Left {
    type Output = String;
    fn add(self, right: Right) -> Self::Output { right.0 }
}

fn main() {
    assert_eq!(operators::add(Left, Right(String::from("owned"))), "owned");
    assert_eq!(operators::negate(42i64), -42);
}
"#,
        true,
    );
    fixture.write(
        "Main.arem",
        r#"
open Alloc.String (from)
open Core.IO
open Std.IO
open Math
open Core.Ops (Sub)
open Core.Cmp.PartialEq (PartialEq)
foreign type Instant = rust "std::time::Instant"
foreign type Duration = rust "core::time::Duration"
foreign impl Sub<Instant> for Instant { type Output = Duration }
foreign impl PartialEq<Duration> for Duration {}
foreign now : Unit -> IO<Instant> = rust "std::time::Instant::now"
foreign zero : Unit -> IO<Duration> = rust "core::time::Duration::default"
let subtract<'a: Sub<'b, Output = 'out>, 'b, 'out> (x : 'a) (y : 'b) : 'out = x - y
let sum : U16 = add 20u16 22u16
let main =
  let* instant = now () in
  let* zero = zero () in
  let elapsed : Duration = subtract instant instant in
  if sum = 42u16 && negate 42i64 = -42i64 && elapsed = zero
  then print_line (String.from "explicit associated outputs") else pure ()
"#,
    );
    fixture.executable("explicit associated outputs\n");
}

#[test]
fn nested_outputs_become_operand_predicates_without_assuming_injectivity() {
    let checked = aremc::check("let combined x y z = (x + y) * z").unwrap();
    let binding = &checked.bindings[0];
    assert_eq!(binding.predicates.len(), 2);
    assert!(
        binding
            .to_string()
            .contains("Core.Ops.Add.Output<'a, 'b>: Core.Ops.Mul<'c>")
    );
    let error =
        aremc::check("open Core.Ops (Add)\nlet bad<'a: Add<'a>> (value : 'a) : 'a = value + value")
            .unwrap_err();
    assert!(
        error
            .message
            .contains("cannot prove associated type equality"),
        "{error}"
    );
}

const LIBRARY: &str = "pub let add left right = left + right\npub let sub left right = left - right\npub let mul left right = left * right\npub let div left right = left / right\npub let neg value = -value\npub let less left right = left < right\npub let equal left right = left = right\npub let nested left right final = (left + right) * final";

#[test]
fn native_library_generics_work_with_distinct_operands_and_noncopy_outputs() {
    let fixture = Fixture::new(LIBRARY);
    for no_std in [false, true] {
        fixture.library("struct Left; struct Right; impl core::ops::Add<Right> for Left { type Output = String; fn add(self, _: Right) -> String { String::from(\"owned\") } } fn main() { assert_eq!(operators::add(Left, Right), \"owned\"); assert_eq!(operators::sub(44i64, 2), 42); assert_eq!(operators::mul(6u16, 7), 42); assert_eq!(operators::div(84u32, 2), 42); assert_eq!(operators::neg(-42i32), 42); assert!(operators::less(1.0f64, 2.0)); assert!(operators::equal(String::from(\"a\"), String::from(\"a\"))); assert_eq!(operators::nested(20i32, 1i32, 2i32), 42); }", no_std);
    }
}

#[test]
fn inferred_operators_specialize_at_multiple_types_in_executables() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nopen Std.IO\nlet add left right = left + right\nlet less left right = left < right\nlet equal left right = left = right\nlet neg value = -value\nlet main = if add 20i32 22 = 42 && add 1.0f64 0.5 = 1.5 && less 1u64 2u64 && equal true true && neg (-42i32) = 42 then print_line (String.from \"operators\") else pure ()").executable("operators\n");
}

#[test]
fn executable_foreign_operands_have_different_native_associated_results() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nopen Std.IO\nopen Core.Ops (Sub)\nopen Core.Cmp.PartialEq (PartialEq)\nforeign type Instant = rust \"std::time::Instant\"\nforeign type Duration = rust \"core::time::Duration\"\nforeign impl Sub<Instant> for Instant { type Output = Duration }\nforeign impl PartialEq<Duration> for Duration {}\nforeign now : Unit -> IO<Instant> = rust \"std::time::Instant::now\"\nforeign zero : Unit -> IO<Duration> = rust \"core::time::Duration::default\"\nlet subtract left right = left - right\nlet main = let* zero = zero () in let* instant = now () in if subtract instant instant = zero then print_line (String.from \"associated output\") else pure ()").executable("associated output\n");
}

#[test]
fn imports_preserve_operator_predicates_in_both_backends() {
    let fixture = Fixture::new("open Math\npub let add left right = Math.add left right");
    fixture.write("Math.arem", "pub let add left right = left + right");
    fixture.library(
        "fn main() { assert_eq!(operators::add(20u64, 22u64), 42); }",
        true,
    );
    fixture.write("Main.arem", "open Alloc.String (from)\nopen Core.IO\nopen Std.IO\nopen Math\nlet main = if add 20i32 22 = 42 then print_line (String.from \"imported\") else pure ()");
    fixture.executable("imported\n");
}

#[test]
fn failed_operator_constraints_do_not_create_cli_output() {
    let fixture = Fixture::new("pub let bad (_ : Unit) = true + 1i32");
    for mode in ["--emit-rust", "--emit-rust-bin"] {
        let output = Command::new(env!("CARGO_BIN_EXE_aremc"))
            .current_dir(&fixture.root)
            .args([mode, "Main.arem", "-o", "generated.rs"])
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("Core.Ops.Add"));
        assert!(output.stdout.is_empty());
        assert!(!fixture.root.join("generated.rs").exists());
    }
}

#[test]
fn shared_comparisons_preserve_borrowed_generic_bounds() {
    let fixture = Fixture::new(
        "pub let less (left : &'a) (right : &'b) = left < right\npub let equal (left : &'a) (right : &'b) = left = right",
    );
    fixture.library("fn main() { let left = String::from(\"a\"); let right = String::from(\"b\"); assert!(operators::less(&left, &right)); assert!(operators::equal(&left, &left)); assert_eq!(left, \"a\"); }", true);
}

#[test]
fn ieee_comparisons_and_borrowed_owned_values_execute_without_cloning() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nopen Std.IO\nlet less left right = left < right\nlet equal left right = left = right\nlet not_equal left right = left <> right\nlet main = let nan = 0.0f64 / 0.0f64 in let left = (String.from \"a\") in let right = (String.from \"b\") in if not (less nan nan) && not (equal nan nan) && not_equal nan nan && left < right && left <> right then print_line left else pure ()").executable("a\n");
}

#[test]
fn generic_repeated_moves_need_an_explicit_copy_contract() {
    let fixture = Fixture::new(
        "open Core.Ops (Mul)\npub pure foreign trait Copy = rust \"core::marker::Copy\" {}\npub let square<'a: Mul<'a> + Copy> (value : 'a) : Mul.Output<'a, 'a> = value * value",
    );
    fixture.library("fn main() { assert_eq!(operators::square(7i32), 49); assert_eq!(operators::square(2.0f64), 4.0); }", true);
    let invalid = Fixture::new("pub let square value = value * value");
    invalid.write(
        "generated.rs",
        &aremc::codegen::emit_rust(&invalid.checked()).unwrap(),
    );
    let output = invalid.rustc("generated.rs", &["--crate-type=rlib"], "invalid.rlib");
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("moved value"));
}

#[test]
fn literal_arguments_can_use_explicit_generic_operand_bounds() {
    let signatures = signatures(
        "open Core.Ops (Add)\nlet add_one<'a: Add<I32>> (value : 'a) : Add.Output<'a, I32> = value + 1",
    );
    assert_eq!(
        signatures,
        ["add_one : 'a -> Core.Ops.Add.Output<'a, I32> where 'a: Core.Ops.Add<I32>"]
    );
}

#[test]
fn local_generic_partials_do_not_leak_their_template_operand_variables() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nopen Std.IO\nlet add left right = left + right\nlet partial x = let f = add x in f 1\nlet main = if partial 41i32 = 42 then print_line (String.from \"partial\") else pure ()").executable("partial\n");
}

#[test]
fn operator_construction_does_not_execute_evidence_or_reorder_effects() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nopen Std.IO\nlet observe label = fun once value -> let ignored = unsafe_perform_io (print_line label) in value\nlet value = observe (String.from \"left\") 20i32 + observe (String.from \"right\") 22i32\nlet main = if value = 42 then print_line (String.from \"done\") else pure ()").executable("left\nright\ndone\n");
}
