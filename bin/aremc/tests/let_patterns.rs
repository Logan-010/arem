use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
mod support;

use aremc::project::{ProjectError, check_file};

static NEXT: AtomicU64 = AtomicU64::new(0);

struct Fixture {
    root: PathBuf,
    files: Vec<PathBuf>,
}

impl Fixture {
    fn new(source: &str) -> Self {
        let parent = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/aremc-let-tests");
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

    fn check(&self) -> Result<aremc::project::CheckedProject, ProjectError> {
        check_file(&self.root.join("Main.arem"), None)
    }

    fn emit_library(&self) -> Result<String, ProjectError> {
        aremc::codegen::emit_rust(&self.check().unwrap())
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

    fn library_assertions(&mut self, assertions: &str) {
        let code = self.emit_library().unwrap();
        self.write("generated.rs", &code);
        self.files.push(self.root.join("libarem_sample.rlib"));
        let result = Command::new("rustc")
            .current_dir(&self.root)
            .args([
                "--edition=2024",
                "-Dwarnings",
                "--crate-type=rlib",
                "--crate-name=arem_sample",
            ])
            .arg("generated.rs")
            .arg("-o")
            .arg("libarem_sample.rlib")
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}\n{code}",
            String::from_utf8_lossy(&result.stderr)
        );
        self.write(
            "consumer.rs",
            &format!("use arem_sample as generated;\nfn main() {{ {assertions} }}\n"),
        );
        self.files.push(self.root.join("program"));
        let result = Command::new("rustc")
            .current_dir(&self.root)
            .args([
                "--edition=2024",
                "-Dwarnings",
                "--extern",
                "arem_sample=libarem_sample.rlib",
            ])
            .arg("consumer.rs")
            .arg("-o")
            .arg("program")
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let output = Command::new(self.root.join("program")).output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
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
fn value_lets_destructure_tuples_and_records() {
    Fixture::new(
        r#"
open Alloc.String (from)
open Core.IO
type Settings = { value: I32 }
let main =
  let (a, b) = (3, 5) in
  let { value = v } = { value = 8 } in
  let* _ = print_line (if a + b = 8 then (String.from "eight") else (String.from "no")) in
  let* _ = print_line (if v = a + b then (String.from "matches") else (String.from "no")) in
  pure ()
"#,
    )
    .stdout("eight\nmatches\n");
}

#[test]
fn value_lets_destructure_alternatives_and_aliases() {
    Fixture::new(
        r#"
open Alloc.String (from)
open Core.IO
type Choice = A of I32 | B of I32
let describe (c : Choice) : String =
  match c with
  | A n -> if n = 4 then (String.from "four") else (String.from "other")
  | B n -> if n = 2 then (String.from "two") else (String.from "other")
let main =
  let A m | B m = (A 4) in
  let* _ = print_line (describe (A m)) in
  let whole as A n | whole as B n = (B 2) in
  let* _ = print_line (describe whole) in
  let whole as (a, b) = (21, 2) in
  print_line (if a * b = 42 then (String.from "forty-two") else (String.from "no"))
"#,
    )
    .stdout("four\ntwo\nforty-two\n");
}

#[test]
fn value_lets_accept_wildcard_patterns() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nlet main = let _ = (1, true) in print_line (String.from \"ignored\")")
        .stdout("ignored\n");
}

#[test]
fn value_let_bindings_are_monomorphic() {
    let error = Fixture::new(
        "open Alloc.String (from)\nlet main =\n  let (x, _) = (1i32, 2i32) in\n  let _ = if x = 1i32 then (String.from \"i32\") else (String.from \"no\") in\n  if x = 1i64 then (String.from \"i64\") else (String.from \"no\")",
    )
    .check()
    .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("type mismatch: cannot unify I32 with I64"),
        "{error}"
    );
}

#[test]
fn numeric_literal_let_patterns_are_rejected() {
    let error =
        Fixture::new("open Alloc.String (from)\nlet main = let 5 = 5i32 in (String.from \"done\")")
            .check()
            .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("non-exhaustive parameter or let pattern"),
        "{error}"
    );
    let error = Fixture::new(
        "open Alloc.String (from)\nlet main = let 5i32 = 5i32 in (String.from \"done\")",
    )
    .check()
    .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("non-exhaustive parameter or let pattern"),
        "{error}"
    );
}

#[test]
fn numeric_literal_parameter_patterns_are_rejected() {
    // Regression: unresolved numeric literal patterns used to panic inside
    // coverage instead of producing a diagnostic.
    let error = Fixture::new(
        "open Alloc.String (from)\nlet f (5) = (String.from \"five\")\nlet main = f 5",
    )
    .check()
    .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("non-exhaustive parameter or let pattern"),
        "{error}"
    );
}

#[test]
fn let_aliases_reject_duplicate_bindings() {
    let error = Fixture::new("let main = let a as (a, b) = (1, 2) in a")
        .check()
        .unwrap_err();
    assert!(
        error.to_string().contains("duplicate pattern binding `a`"),
        "{error}"
    );
}

#[test]
fn plain_name_lets_keep_the_generalized_binding_path() {
    let parsed = aremc::parser::parse("let main = let x = 5 in x").unwrap();
    let aremc::syntax::Item::Let(binding) = &parsed.items[0] else {
        panic!()
    };
    let aremc::syntax::ExprKind::Let {
        bindings: group, ..
    } = &binding[0].value.kind
    else {
        panic!()
    };
    assert_eq!(group[0].name, "x");

    let parsed = aremc::parser::parse("let main = let (a, b) = (1, 2) in a").unwrap();
    let aremc::syntax::Item::Let(binding) = &parsed.items[0] else {
        panic!()
    };
    let aremc::syntax::ExprKind::LetPattern { pattern, .. } = &binding[0].value.kind else {
        panic!()
    };
    assert!(matches!(
        pattern.kind,
        aremc::syntax::PatternKind::Tuple { .. }
    ));
}

#[test]
fn library_let_patterns_lower_to_exhaustive_matches() {
    let mut fixture = Fixture::new(
        "pub type Choice = A of I32 | B of I32\npub let first (value : Choice) : I32 = let A m | B m = value in m\npub let total (value : I32 * I32) : I32 = let whole as (a, b) = value in a + b\npub let product (value : I32 * I32) : I32 = let (a, b) = value in a * b",
    );
    let code = fixture.emit_library().unwrap();
    assert!(
        code.contains("unreachable!(\"checked exhaustive Arem match\")"),
        "{code}"
    );
    fixture.library_assertions(
        "assert_eq!(generated::first(generated::Choice::A(1)), 1);\nassert_eq!(generated::first(generated::Choice::B(9)), 9);\nassert_eq!(generated::total((3, 5)), 8);\nassert_eq!(generated::product((6, 7)), 42);",
    );
}
