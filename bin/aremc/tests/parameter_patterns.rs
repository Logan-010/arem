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
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/aremc-param-tests");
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
fn fn_parameters_destructure_alternatives_and_aliases() {
    Fixture::new(
        r#"
open Alloc.String (from)
type Choice = A of I32 | B of I32
open Core.IO
let label (A x | B x) = if x = 1 then (String.from "one") else (String.from "other")
let second (whole as (a, b)) = if a > b then (String.from "left") else (String.from "right")
let main =
  let* _ = print_line (label (A 1)) in
  let* _ = print_line (label (B 9)) in
  let* _ = print_line (second (3, 5)) in
  print_line (second (7, 2))
"#,
    )
    .stdout("one\nother\nright\nleft\n");
}

#[test]
fn fn_expressions_destructure_parameter_patterns() {
    Fixture::new(
        r#"
open Alloc.String (from)
type Choice = A of I32 | B of I32
open Core.IO
let pick = fun (A x | B x) -> if x = 4 then (String.from "four") else (String.from "other")
let total = fun (whole as (a, b)) -> if a < b then (String.from "right") else (String.from "left")
let main =
  let* _ = print_line (pick (A 4)) in
  let* _ = print_line (pick (B 9)) in
  let* _ = print_line (total (3, 5)) in
  print_line (total (8, 1))
"#,
    )
    .stdout("four\nother\nright\nleft\n");
}

#[test]
fn let_bindings_destructure_parameter_patterns() {
    Fixture::new(
        r#"
open Alloc.String (from)
type Choice = A of I32 | B of I32
open Core.IO
let describe (A x | B x) = if x = 1 then (String.from "one") else (String.from "other")
let main =
  let* first = pure (A 1) in
  let* (A x | B x) = pure (B 2) in
  let* (whole as (a, b)) = pure (4, 5) in
  let* _ = print_line (describe first) in
  let* _ = print_line (describe (A x)) in
  let* _ = print_line (if a + b = 9 then (String.from "nine") else (String.from "no")) in
  pure ()
"#,
    )
    .stdout("one\nother\nnine\n");
}

#[test]
fn non_exhaustive_parameter_patterns_are_rejected() {
    let error = Fixture::new("open Core.Option\nlet f (Some x) = x")
        .check()
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("non-exhaustive parameter or let pattern"),
        "{error}"
    );
    let error = Fixture::new("type Choice = A of I32 | B of I32\nlet f (A x) = x")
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
fn duplicate_parameter_bindings_are_rejected() {
    // The same name across two distinct parameters.
    let error = Fixture::new("let f (a, _) a = a").check().unwrap_err();
    assert!(error.to_string().contains("duplicate parameter"), "{error}");
    // The same name twice inside one parameter pattern.
    let error = Fixture::new("let f (a, a) = a").check().unwrap_err();
    assert!(
        error.to_string().contains("duplicate pattern binding"),
        "{error}"
    );
}

#[test]
fn alternative_parameter_patterns_must_bind_the_same_names() {
    let error = Fixture::new("let f ((a, _) | (_, b)) = a")
        .check()
        .unwrap_err();
    assert!(
        error.to_string().contains("must bind the same names"),
        "{error}"
    );
}

#[test]
fn wildcard_and_annotated_parameters_still_use_the_bare_path() {
    Fixture::new(
        r#"
open Alloc.String (from)
open Core.IO
let echo (text : String) = text
let ignore (_ : String) = (String.from "ignored")
let main =
  let* _ = print_line (echo (String.from "42")) in
  print_line (ignore (String.from "7"))
"#,
    )
    .stdout("42\nignored\n");
}
