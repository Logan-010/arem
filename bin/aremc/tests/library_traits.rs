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
fn unsupported_live_gat_contracts_fail_before_cli_output() {
    let fixture = Fixture::new("pub trait Family { type Value<'a>; let wrap : 'a -> Value<'a> }");
    let output = Command::new(env!("CARGO_BIN_EXE_aremc"))
        .current_dir(&fixture.root)
        .args(["--emit-rust", "Main.arem", "-o", "generated.rs"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("Main.arem:1:"), "{stderr}");
    assert!(stderr.contains("generic associated types"), "{stderr}");
    assert!(output.stdout.is_empty());
    assert!(!fixture.root.join("generated.rs").exists());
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
