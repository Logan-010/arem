use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_DIRECTORY: AtomicU64 = AtomicU64::new(0);

struct Fixture {
    root: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        // Keep test artifacts in the ignored workspace target directory, with
        // unique paths for concurrent tests. Cleanup only this fixture's files.
        let parent = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/aremdoc-tests");
        fs::create_dir_all(&parent).unwrap();
        let id = NEXT_DIRECTORY.fetch_add(1, Ordering::Relaxed);
        let root = parent.join(format!("{}-{id}", std::process::id()));
        fs::create_dir(&root).unwrap();
        Self { root }
    }

    fn source(&self, text: &str) {
        fs::write(self.root.join("Example.arem"), text).unwrap();
    }

    fn command(&self, arguments: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_aremdoc"))
            .current_dir(&self.root)
            .args(arguments)
            .output()
            .unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        // All possible files are known; do not recursively remove a broad path.
        let _ = fs::remove_file(self.root.join("Example.arem"));
        let _ = fs::remove_file(self.root.join("docs/index.html"));
        let _ = fs::remove_dir(self.root.join("docs"));
        let _ = fs::remove_file(self.root.join("target/aremdoc/index.html"));
        let _ = fs::remove_dir(self.root.join("target/aremdoc"));
        let _ = fs::remove_dir(self.root.join("target"));
        let _ = fs::remove_dir(&self.root);
    }
}

#[test]
fn generates_documentation_from_the_example() {
    let fixture = Fixture::new();
    fixture.source(include_str!("../../../examples/Math.arem"));
    let output = fixture.command(&["Example.arem", "--output", "docs"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let html = fs::read_to_string(fixture.root.join("docs/index.html")).unwrap();
    assert!(html.contains("Adds two numbers."));
    assert!(html.contains("let add x y"));
    assert!(html.contains("let square x"));
    assert!(!html.contains("ordinary inline comment"));
    assert!(String::from_utf8_lossy(&output.stdout).contains("docs/index.html"));
}

#[test]
fn uses_default_output_and_can_regenerate() {
    let fixture = Fixture::new();
    fixture.source("(** Original docs. *)\nlet x = 1");
    assert!(fixture.command(&["Example.arem"]).status.success());
    fixture.source("(** Updated docs. *)\nlet y = 2");
    assert!(fixture.command(&["Example.arem"]).status.success());
    let html = fs::read_to_string(fixture.root.join("target/aremdoc/index.html")).unwrap();
    assert!(html.contains("Updated docs."));
    assert!(!html.contains("Original docs."));
}

#[test]
fn syntax_errors_report_path_line_column_and_do_not_create_output() {
    let fixture = Fixture::new();
    fixture.source("-- comment\nlet x =");
    let output = fixture.command(&["Example.arem", "-o", "docs"]);
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("Example.arem:2:8: expected an expression")
    );
    assert!(!fixture.root.join("docs").exists());
}

#[test]
fn invalid_source_preserves_an_existing_page() {
    let fixture = Fixture::new();
    fixture.source("let x = 1");
    assert!(
        fixture
            .command(&["Example.arem", "-o", "docs"])
            .status
            .success()
    );
    let original = fs::read(fixture.root.join("docs/index.html")).unwrap();
    fixture.source("(* unterminated");
    assert!(
        !fixture
            .command(&["Example.arem", "-o", "docs"])
            .status
            .success()
    );
    assert_eq!(
        fs::read(fixture.root.join("docs/index.html")).unwrap(),
        original
    );
}

#[test]
fn help_and_version_succeed_without_input() {
    let fixture = Fixture::new();
    let help = fixture.command(&["--help"]);
    assert!(help.status.success());
    assert!(String::from_utf8_lossy(&help.stdout).contains("Usage: aremdoc"));
    let version = fixture.command(&["--version"]);
    assert!(version.status.success());
    assert_eq!(
        String::from_utf8_lossy(&version.stdout).trim(),
        format!("aremdoc {}", env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn invalid_arguments_and_missing_files_fail() {
    let fixture = Fixture::new();
    for args in [
        vec![],
        vec!["--unknown"],
        vec!["-o"],
        vec!["-o", "--help"],
        vec!["missing.arem"],
        vec!["wrong.txt"],
        vec!["one.arem", "two.arem"],
    ] {
        let output = fixture.command(&args);
        assert!(!output.status.success(), "accepted {args:?}");
        assert!(!output.stderr.is_empty());
    }
}

#[test]
fn output_filesystem_errors_fail_without_modifying_source() {
    let fixture = Fixture::new();
    fixture.source("let x = 1");
    let output = fixture.command(&["Example.arem", "-o", "Example.arem"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("cannot create"));
    assert_eq!(
        fs::read_to_string(fixture.root.join("Example.arem")).unwrap(),
        "let x = 1"
    );
}

#[test]
fn option_terminator_allows_positional_input() {
    let fixture = Fixture::new();
    fixture.source("let x = 1");
    assert!(
        fixture
            .command(&["-o", "docs", "--", "Example.arem"])
            .status
            .success()
    );
}

#[test]
fn documents_bundled_core_without_any_input_file() {
    let fixture = Fixture::new();
    let output = fixture.command(&["--core", "Core.Cmp", "-o", "docs"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let html = fs::read_to_string(fixture.root.join("docs/index.html")).unwrap();
    assert!(html.contains("Module Core.Cmp"));
    assert!(html.contains("Returns the smaller of two integers."));
    assert!(html.contains("let min (left : Int) (right : Int) : Int"));
    assert!(!fixture.root.join("Core").exists());
}

#[test]
fn bundled_prelude_documentation_contains_its_public_wrappers() {
    let fixture = Fixture::new();
    let output = fixture.command(&["--core", "Core.Prelude", "-o", "docs"]);
    assert!(output.status.success());
    let html = fs::read_to_string(fixture.root.join("docs/index.html")).unwrap();
    for name in ["not", "min", "max", "abs", "signum"] {
        assert!(html.contains(&format!("<h2>{name}</h2>")));
    }
}

#[test]
fn invalid_core_arguments_do_not_create_output() {
    let fixture = Fixture::new();
    fixture.source("let x = 1");
    for arguments in [
        vec!["--core"],
        vec!["--core", "--help"],
        vec!["--core", "Core.Missing"],
        vec!["--core", "Core.cmp"],
        vec!["--core", "core.cmp"],
        vec!["--core", "Core.Cmp", "Example.arem"],
        vec!["--core", "Core.Cmp", "--core", "Core.Bool"],
    ] {
        let output = fixture.command(&arguments);
        assert!(!output.status.success(), "accepted {arguments:?}");
        assert!(!fixture.root.join("target").exists());
    }
}
