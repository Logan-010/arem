use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
mod support;

static NEXT: AtomicU64 = AtomicU64::new(0);

struct Fixture {
    root: PathBuf,
}
impl Fixture {
    fn new(source: &str) -> Self {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/aremc-core-cmp-tests")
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
    fn rustc(&self, source: &str, args: &[&str], output: &str) -> Output {
        Command::new("rustc")
            .current_dir(&self.root)
            .args(["--edition=2024", "-Dwarnings", source])
            .args(args)
            .args(["-o", output])
            .output()
            .unwrap()
    }
    fn compile_executable(&self) -> Output {
        self.write(
            "generated.rs",
            &aremc::executable::emit_rust_bin(&self.checked()).unwrap(),
        );
        self.rustc("generated.rs", &[], "program")
    }
    fn executable(&self, expected: &str) {
        succeeds(self.compile_executable());
        let output = Command::new(self.root.join("program")).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&output.stdout), expected);
        succeeds(output);
    }
    fn library(&self, checked: &aremc::project::CheckedProject, consumer: &str, no_std: bool) {
        let rust = if no_std {
            aremc::codegen::emit_rust_no_std(checked)
        } else {
            aremc::codegen::emit_rust(checked)
        }
        .unwrap();
        self.write("generated.rs", &rust);
        succeeds(self.rustc(
            "generated.rs",
            &["--crate-type=rlib", "--crate-name=comparison"],
            "libcomparison.rlib",
        ));
        self.write("consumer.rs", consumer);
        succeeds(self.rustc(
            "consumer.rs",
            &["--extern", "comparison=libcomparison.rlib"],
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

#[test]
fn core_cmp_and_prelude_have_the_same_constrained_consuming_contracts() {
    for module in ["Cmp", "Prelude"] {
        let checked = aremc::project::check_core(&["Core".into(), module.into()]).unwrap();
        for name in ["min", "max"] {
            let binding = checked
                .entry()
                .bindings
                .iter()
                .find(|binding| binding.name == name)
                .unwrap();
            assert_eq!(
                binding.to_string(),
                format!("{name} : 'a -> FnOnce<'a, 'a> where 'a: Core.Cmp.Ord.Ord")
            );
        }
    }
}

#[test]
fn numeric_widths_and_nonnumeric_total_orders_check_through_prelude() {
    let checked = aremc::check("open Alloc.String\nlet byte = min 2u8 1u8\nlet wide = max 1u64 2u64\nlet signed = min (-1i64) 2i64\nlet flag = max false true\nlet letter = min 'b' 'a'\nlet text = min (String.from \"b\") (String.from \"a\")\nlet unit = min () ()\nlet contextual : U16 = min 1 2").unwrap();
    assert_eq!(
        checked
            .bindings
            .iter()
            .map(|binding| binding.ty.to_string())
            .collect::<Vec<_>>(),
        ["U8", "U64", "I64", "Bool", "Char", "String", "Unit", "U16"]
    );
    assert!(
        checked
            .bindings
            .iter()
            .all(|binding| binding.predicates.is_empty())
    );
}

#[test]
fn floats_cannot_use_total_order_helpers_but_partial_comparisons_still_work() {
    for module in ["", "unopen Core.Prelude\nopen Core.Cmp\n"] {
        for name in ["min", "max"] {
            let source = format!("{module}let bad = {name} 1.0f64 2.0f64");
            let error = aremc::check(&source).unwrap_err();
            assert!(
                error
                    .message
                    .contains("no implementation of `Core.Cmp.Ord.Ord` for `F64`"),
                "{error}"
            );
        }
    }
    assert!(aremc::check("let less = 1.0f64 < 2.0f64").is_ok());
}

#[test]
fn default_prelude_partials_consume_owned_strings_once() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nopen Std.IO\nlet smaller : FnOnce<String, String> = min (String.from \"b\")\nlet larger : FnOnce<String, String> = max (String.from \"b\")\nlet main = let* _ = print_line (smaller (String.from \"a\")) in print_line (larger (String.from \"z\"))").executable("a\nz\n");
}

#[test]
fn explicit_core_cmp_imports_execute_at_multiple_native_types() {
    Fixture::new("unopen Core.Prelude\nopen Alloc.String (from)\nopen Core.IO\nopen Std.IO\nopen Core.Cmp (min, max)\nlet main = if min 2u8 1u8 = 1u8 && max 1u64 2u64 = 2u64 && max false true then print_line (min (String.from \"b\") (String.from \"a\")) else pure ()").executable("a\n");
}

#[test]
fn partials_remain_consuming_even_when_the_capture_is_copy() {
    for source in [
        "open Core.IO\nlet saved : FnOnce<I32, I32> = min 20i32\nlet main = let first = saved 1i32 in let second = saved 2i32 in pure ()",
        "open Core.IO\nopen Alloc.String\nlet saved : FnOnce<String, String> = max (String.from \"b\")\nlet main = let first = saved (String.from \"a\") in let second = saved (String.from \"z\") in pure ()",
    ] {
        let output = Fixture::new(source).compile_executable();
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("moved value"));
    }
}

#[test]
fn owned_arguments_are_not_implicitly_cloned_by_forwarding() {
    let output = Fixture::new("open Alloc.String (from)\nopen Core.IO\nopen Std.IO\nlet text = (String.from \"owned\")\nlet selected = min text (String.from \"z\")\nlet main = print_line text").compile_executable();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("moved value"));
}

#[test]
fn a_partial_evaluates_its_left_argument_once_before_its_right_argument() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nopen Std.IO\nlet observe label = fun once value -> let ignored = unsafe_perform_io (print_line label) in value\nlet saved = min (observe (String.from \"left\") (String.from \"b\"))\nlet main = print_line (saved (observe (String.from \"right\") (String.from \"a\")))").executable("left\nright\na\n");
}

const CONSUMER: &str = r#"
use core::cmp::Ordering;
struct Owned { key: i32, tag: &'static str }
impl PartialEq for Owned { fn eq(&self, other: &Self) -> bool { self.key == other.key } }
impl Eq for Owned {}
impl PartialOrd for Owned { fn partial_cmp(&self, other: &Self) -> Option<Ordering> { Some(self.cmp(other)) } }
impl Ord for Owned { fn cmp(&self, other: &Self) -> Ordering { self.key.cmp(&other.key) } }
fn owned(key: i32, tag: &'static str) -> Owned { Owned { key, tag } }
fn main() {
    assert_eq!(comparison::min(2u8, 1u8), 1);
    assert_eq!(comparison::max(1u64, 2u64), 2);
    assert_eq!(comparison::min(String::from("b"), String::from("a")), "a");
    assert_eq!(comparison::max(String::from("b"), String::from("z")), "z");
    assert_eq!(comparison::min(owned(1, "left"), owned(1, "right")).tag, "left");
    assert_eq!(comparison::max(owned(1, "left"), owned(1, "right")).tag, "right");
    assert_eq!(comparison::min(owned(2, "high"), owned(1, "low")).tag, "low");
    assert_eq!(comparison::max(owned(2, "high"), owned(1, "low")).tag, "high");
}
"#;

#[test]
fn bundled_core_cmp_and_prelude_link_from_separate_noncopy_rust_consumers() {
    let fixture = Fixture::new("");
    for module in ["Cmp", "Prelude"] {
        let checked = aremc::project::check_core(&["Core".into(), module.into()]).unwrap();
        for no_std in [false, true] {
            fixture.library(&checked, CONSUMER, no_std);
        }
    }
}

#[test]
fn file_exports_preserve_ord_bounds_through_both_forwarding_paths() {
    for imports in ["", "unopen Core.Prelude\nopen Core.Cmp\n"] {
        let fixture = Fixture::new(&format!(
            "{imports}pub let min left = fun once right -> min left right\npub let max left = fun once right -> max left right"
        ));
        let checked = fixture.checked();
        for no_std in [false, true] {
            fixture.library(&checked, CONSUMER, no_std);
        }
    }
}

#[test]
fn invalid_total_order_calls_do_not_create_cli_outputs() {
    let fixture = Fixture::new("pub let bad (_ : Unit) = min 1.0f32 2.0f32");
    for mode in ["--emit-rust", "--emit-rust-bin"] {
        let output = Command::new(env!("CARGO_BIN_EXE_aremc"))
            .current_dir(&fixture.root)
            .args([mode, "Main.arem", "-o", "generated.rs"])
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("Core.Cmp.Ord.Ord"));
        assert!(output.stdout.is_empty());
        assert!(!fixture.root.join("generated.rs").exists());
    }
}

#[test]
fn rust_consumers_cannot_bypass_the_total_order_bound_with_floats() {
    let fixture = Fixture::new(
        "pub let min left = fun once right -> min left right\npub let max left = fun once right -> max left right",
    );
    fixture.library(&fixture.checked(), CONSUMER, true);
    for call in ["min(1.0f64, 2.0f64)", "max(1.0f32, 2.0f32)"] {
        fixture.write(
            "consumer.rs",
            &format!("fn main() {{ let _ = comparison::{call}; }}"),
        );
        let output = fixture.rustc(
            "consumer.rs",
            &["--extern", "comparison=libcomparison.rlib"],
            "invalid-consumer",
        );
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("Ord"));
    }
}
