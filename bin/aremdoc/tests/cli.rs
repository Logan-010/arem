use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_DIRECTORY: AtomicU64 = AtomicU64::new(0);

#[test]
fn inferred_list_documentation_shows_product_payload_without_node_workaround() {
    let fixture = Fixture::new();
    let output = fixture.command(&["--infer", "--alloc", "Alloc.List", "-o", "docs"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let html = fs::read_to_string(fixture.root.join("docs/index.html")).unwrap();
    assert!(html.contains("Cons of &#39;a * List&lt;&#39;a&gt;"));
    assert!(!html.contains("Node&lt;"));
    assert!(!html.contains("@tuple"));
}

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
        let _ = fs::remove_file(self.root.join("Library.arem"));
        let _ = fs::remove_file(self.root.join("src/Example.arem"));
        let _ = fs::remove_dir(self.root.join("src"));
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
    assert!(html.contains("let square (x : I32)"));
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
    assert!(html.contains("Consumes two totally ordered values and returns the smaller one."));
    assert!(html.contains("let min left"));
    let output = fixture.command(&["--infer", "--core", "Core.Cmp", "-o", "docs"]);
    assert!(output.status.success());
    let html = fs::read_to_string(fixture.root.join("docs/index.html")).unwrap();
    assert!(html.contains("FnOnce&lt;&#39;a, &#39;a&gt;"));
    assert!(html.contains("Core.Cmp.Ord.Ord"));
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

#[test]
fn inferred_documentation_renders_polymorphism_constraints_and_escaped_projections() {
    let fixture = Fixture::new();
    fixture.source("pub trait Convert { type Output; let convert : Self -> Output }\n(** <script>not HTML</script> *)\npub let convert value = Convert.convert value\nlet identity value = value");
    let output = fixture.command(&["--infer", "Example.arem", "-o", "docs"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let html = fs::read_to_string(fixture.root.join("docs/index.html")).unwrap();
    assert!(html.contains("identity : &#39;a -&gt; &#39;a"));
    assert!(html.contains("Example.Convert.Output&lt;&#39;a&gt; where &#39;a: Example.Convert"));
    assert!(html.contains("pub let convert value"));
    assert!(html.contains("&lt;script&gt;not HTML&lt;/script&gt;"));
    assert!(!html.contains("<script>"));
}

#[test]
fn inferred_shadowed_bindings_are_matched_by_span_not_name() {
    let fixture = Fixture::new();
    fixture.source("let value = 1\nlet value = true");
    assert!(
        fixture
            .command(&["--infer", "Example.arem", "-o", "docs"])
            .status
            .success()
    );
    let html = fs::read_to_string(fixture.root.join("docs/index.html")).unwrap();
    assert_eq!(html.matches("value : I32").count(), 1);
    assert_eq!(html.matches("value : Bool").count(), 1);
    assert!(html.contains("id=\"binding-0\""));
    assert!(html.contains("id=\"binding-1\""));
    assert!(html.find("value : I32").unwrap() < html.find("value : Bool").unwrap());
}

#[test]
fn inferred_docs_resolve_imports_from_an_explicit_source_root() {
    let fixture = Fixture::new();
    fs::create_dir(fixture.root.join("src")).unwrap();
    fs::write(
        fixture.root.join("src/Example.arem"),
        "open Library\nlet answer = identity true",
    )
    .unwrap();
    fs::write(
        fixture.root.join("Library.arem"),
        "pub let identity value = value",
    )
    .unwrap();
    let missing = fixture.command(&["--infer", "src/Example.arem", "-o", "docs"]);
    assert!(!missing.status.success());
    assert!(!fixture.root.join("docs").exists());
    let output = fixture.command(&[
        "--infer",
        "--source-root",
        ".",
        "src/Example.arem",
        "-o",
        "docs",
    ]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let html = fs::read_to_string(fixture.root.join("docs/index.html")).unwrap();
    assert!(html.contains("answer : Bool"));
    assert!(!html.contains("<h2>identity</h2>"));
}

#[test]
fn inferred_core_docs_use_canonical_names_without_local_core_sources() {
    let fixture = Fixture::new();
    let output = fixture.command(&["--infer", "--core", "Core.Option", "-o", "docs"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let html = fs::read_to_string(fixture.root.join("docs/index.html")).unwrap();
    assert!(html.contains("Core.Option.Option&lt;&#39;a&gt;"));
    assert!(!html.contains("Standalone"));
    assert!(!fixture.root.join("Core").exists());
}

#[test]
fn checked_docs_never_execute_actions_or_unsafe_initializers() {
    let fixture = Fixture::new();
    fixture.source("open Core.IO\nopen Std.IO\nlet danger = unsafe_perform_io (print_line \"DO NOT EXECUTE\")\nlet rec loop value = loop value\nlet main : IO<Unit> = let* _ = print_line \"ALSO DEFERRED\" in pure ()");
    let output = fixture.command(&["--infer", "Example.arem", "-o", "docs"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        "Generated docs/index.html"
    );
    assert!(output.stderr.is_empty());
    let html = fs::read_to_string(fixture.root.join("docs/index.html")).unwrap();
    assert!(html.contains("main : IO&lt;Unit&gt;"));
    assert!(!html.contains("DO NOT EXECUTE"));
}

#[test]
fn type_errors_preserve_existing_docs_while_syntax_only_mode_remains_available() {
    let fixture = Fixture::new();
    fixture.source("let value = true + 1");
    assert!(
        fixture
            .command(&["Example.arem", "-o", "docs"])
            .status
            .success()
    );
    let original = fs::read(fixture.root.join("docs/index.html")).unwrap();
    let output = fixture.command(&["--infer", "Example.arem", "-o", "docs"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("Example.arem:1:"));
    assert_eq!(
        fs::read(fixture.root.join("docs/index.html")).unwrap(),
        original
    );
    assert!(output.stdout.is_empty());
}

#[test]
fn dependency_errors_and_cycles_fail_before_creating_docs() {
    let fixture = Fixture::new();
    fixture.source("open Library\nlet value = 1");
    for (dependency, message) in [
        ("let broken = true + 1", "Library.arem:1:"),
        ("open Example", "cyclic module import"),
    ] {
        fs::write(fixture.root.join("Library.arem"), dependency).unwrap();
        let output = fixture.command(&["--infer", "Example.arem", "-o", "docs"]);
        assert!(!output.status.success());
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains(message), "{stderr}");
        assert!(!fixture.root.join("docs").exists());
    }
}

#[test]
fn invalid_inference_options_do_not_create_output() {
    let fixture = Fixture::new();
    fixture.source("let value = 1");
    for args in [
        vec!["--source-root"],
        vec!["--infer", "--source-root", "--help"],
        vec!["--source-root", ".", "Example.arem"],
        vec!["--infer", "--source-root", ".", "--core", "Core.Bool"],
        vec![
            "--infer",
            "--source-root",
            ".",
            "--source-root",
            ".",
            "Example.arem",
        ],
        vec!["--infer", "--source-root", "missing", "Example.arem"],
    ] {
        let output = fixture.command(&args);
        assert!(!output.status.success(), "accepted {args:?}");
        assert!(!fixture.root.join("target").exists());
    }
}

#[test]
fn inferred_docs_accept_generic_records_and_preserve_declaration_doc_boundaries() {
    let fixture = Fixture::new();
    fixture.source("(** Record declaration docs. *)\npub type Record<'a> = { name: String; pub data: 'a };\n(** Construct a record. *)\npub let make value = { name = \"sample\"; data = value }");
    let output = fixture.command(&["--infer", "Example.arem", "-o", "docs"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let html = fs::read_to_string(fixture.root.join("docs/index.html")).unwrap();
    assert!(html.contains("make : &#39;a -&gt; Example.Record&lt;&#39;a&gt;"));
    assert!(html.contains("Construct a record."));
    assert!(html.contains("Record declaration docs."));
    let function = html.split("<section id=\"binding-1\"").nth(1).unwrap();
    assert!(!function.contains("Record declaration docs."));
}

#[test]
fn checked_docs_pair_source_arguments_with_inferred_types() {
    let fixture = Fixture::new();
    fixture.source(
        "pub let keep (first : 'a) second = (first, second)\n\
         pub let choose (left, (* internal *) right) = fun once _ -> left\n\
         pub let forward = keep\n",
    );
    let output = fixture.command(&["--infer", "Example.arem", "-o", "docs"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let html = fs::read_to_string(fixture.root.join("docs/index.html")).unwrap();
    let sections: Vec<_> = html.split("<section id=").collect();
    assert!(sections[1].contains("<code>first</code></dt><dd><code>&#39;a</code>"));
    assert!(sections[1].contains("<code>second</code></dt><dd><code>&#39;b</code>"));
    assert!(
        sections[2].contains("<code>(left,   right)</code></dt><dd><code>&#39;a * &#39;b</code>")
    );
    assert!(sections[2].contains("<code>_</code></dt><dd><code>&#39;c</code>"));
    assert!(!sections[2].contains("internal"));
    assert!(!sections[3].contains("Function arguments"));
}

#[test]
fn checked_declaration_example_includes_foreign_and_impl_signatures_without_hidden_members() {
    let fixture = Fixture::new();
    fixture.source(include_str!("../../../examples/Documentation.arem"));
    let output = fixture.command(&["--infer", "Example.arem", "-o", "docs"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let html = fs::read_to_string(fixture.root.join("docs/index.html")).unwrap();
    assert!(html.contains("describe : Example.Person -&gt; String"));
    assert!(html.contains("<code>person</code></dt><dd><code>Example.Person</code>"));
    assert!(html.contains("read_text : String -&gt; IO&lt;Core.Result.Result&lt;String,"));
    assert!(html.contains("Result&lt;String, ReadError&gt;"));
    assert!(html.contains("Explicit Rust implementation evidence."));
    assert!(html.contains("foreign impl NativeDefault for U8"));
    assert!(!html.contains("session: String"));
    assert!(!html.contains("This field and its documentation are hidden"));
    assert!(!html.contains("person.name"));
    assert!(String::from_utf8_lossy(&output.stdout).starts_with("Generated docs/index.html"));
}

#[test]
fn malformed_declarations_preserve_existing_docs_and_fail_before_new_output() {
    let fixture = Fixture::new();
    fixture.source("pub type Valid = { pub value: I32 }");
    assert!(
        fixture
            .command(&["Example.arem", "-o", "docs"])
            .status
            .success()
    );
    let original = fs::read(fixture.root.join("docs/index.html")).unwrap();
    for source in [
        "pub type Broken = { pub value: }",
        "pub trait Broken { let method : }",
        "foreign impl Broken for I32 { type Output = }",
        "pub foreign broken : String -> IO<Unit> = rust",
    ] {
        fixture.source(source);
        let output = fixture.command(&["Example.arem", "-o", "docs"]);
        assert!(!output.status.success(), "{source}");
        assert!(String::from_utf8_lossy(&output.stderr).contains("Example.arem:1:"));
        assert!(output.stdout.is_empty());
        assert_eq!(
            fs::read(fixture.root.join("docs/index.html")).unwrap(),
            original
        );
    }
}

#[test]
fn bundled_io_declaration_docs_preserve_opacity_and_document_the_runner() {
    let fixture = Fixture::new();
    let output = fixture.command(&["--infer", "--core", "Core.IO", "-o", "docs"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let html = fs::read_to_string(fixture.root.join("docs/index.html")).unwrap();
    assert!(html.contains("pub opaque type IO&lt;&#39;a&gt;"));
    assert!(html.contains("Explicit purity escape hatch"));
    assert!(html.contains("aria-label=\"Inferred signature\""));
    assert!(!fixture.root.join("Core").exists());
    assert!(!html.contains("IO of FnOnce"));
}

#[test]
fn bundled_function_documentation_shows_reusable_and_consuming_contracts() {
    let fixture = Fixture::new();
    let output = fixture.command(&["--infer", "--core", "Core.Function", "-o", "docs"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let html = fs::read_to_string(fixture.root.join("docs/index.html")).unwrap();
    for name in [
        "identity",
        "apply",
        "apply_once",
        "compose",
        "compose_once",
        "constant",
        "constant_ref",
        "flip",
    ] {
        assert!(html.contains(&format!("<h2>{name}</h2>")));
    }
    assert!(html.contains("Each invocation owns its argument"));
    assert!(html.contains("the completed composition is reusable"));
    assert!(html.contains("FnOnce&lt;"));
    assert!(!fixture.root.join("Core").exists());
}

#[test]
fn bundled_std_io_documentation_is_available_without_local_sources() {
    let fixture = Fixture::new();
    let output = fixture.command(&["--infer", "--std", "Std.IO", "-o", "docs"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let html = fs::read_to_string(fixture.root.join("docs/index.html")).unwrap();
    assert!(html.contains("print_line"));
    assert!(html.contains("IoError"));
    assert!(html.contains("std::io::Error"));
    for args in [
        vec!["--std", "Core.IO"],
        vec!["--core", "Std.IO"],
        vec!["--std", "Std.Unknown"],
    ] {
        assert!(!fixture.command(&args).status.success());
    }
    assert!(!fixture.root.join("Std").exists());
}
