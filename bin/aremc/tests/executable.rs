use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

use aremc::executable::emit_rust_bin;
use aremc::project::check_file;

static NEXT: AtomicU64 = AtomicU64::new(0);

#[test]
fn selective_imports_and_unopen_compile_with_definition_site_scopes() {
    let mut fixture = Fixture::new(
        "open Core.IO (print_line)\nopen Library (Box, Box (Box), render)\nlet first = Box \"selected\"\nlet captured value = render value\nunopen Library (Box, Box (Box), render)\nlet second = Library.Box \"qualified\"\nlet render value = print_line \"local\"\nunopen Library\nlet main = let* _ = captured first in let* _ = Library.render second in render ()",
    );
    fixture.write("Library.arem", "open Core.IO (print_line)\npub type Box<'a> = Box of 'a\npub let render action = match action with | Box value -> print_line value");
    fixture.stdout("selected\nqualified\nlocal\n");
}

#[test]
fn implementation_headers_check_arity_declarations_and_specialization() {
    let body = "{ type Action<'b> = Box<'b>; let pure value = Box value; let bind action next = match action with | Box value -> next value }";
    for (header, message) in [
        ("impl<'a> Monad for Box<'a>", None),
        ("impl Monad for Box", Some("expects 1 type argument")),
        ("impl Monad for Box<'a>", Some("undeclared type variable")),
        (
            "impl<'a> Monad for Box<'b>",
            Some("undeclared type variable"),
        ),
        (
            "impl Monad for Box<Int>",
            Some("specialized implementations are not supported"),
        ),
        (
            "impl<'a, 'b> Monad for Box<'a>",
            Some("forward its declared type parameters"),
        ),
    ] {
        let source = format!(
            "open Core.IO (pure)\nopen Core.Monad\ntype Box<'a> = Box of 'a\n{header} {body}\nlet main = pure ()"
        );
        let fixture = Fixture::new(&source);
        match message {
            None => {
                fixture.emit().unwrap();
            }
            Some(message) => {
                let error = fixture.emit().unwrap_err();
                assert!(error.contains(message), "{source}\n{error}");
            }
        }
    }
}

struct Fixture {
    root: PathBuf,
    files: Vec<PathBuf>,
}

impl Fixture {
    fn new(source: &str) -> Self {
        let parent =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/aremc-executable-tests");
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
        fs::write(&path, source).unwrap();
        self.files.push(path);
    }

    fn emit(&self) -> Result<String, String> {
        let checked =
            check_file(&self.root.join("Main.arem"), None).map_err(|error| error.to_string())?;
        emit_rust_bin(&checked).map_err(|error| error.to_string())
    }

    fn compile(&mut self) -> PathBuf {
        let rust = self.emit().unwrap();
        self.write("generated.rs", &rust);
        let program = self.root.join("program");
        self.files.push(program.clone());
        let output = Command::new("rustc")
            .args(["--edition=2024", "-Dwarnings", "-C", "overflow-checks=off"])
            .arg(self.root.join("generated.rs"))
            .arg("-o")
            .arg(&program)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}\n{rust}",
            String::from_utf8_lossy(&output.stderr)
        );
        program
    }

    fn run(&mut self) -> Output {
        Command::new(self.compile()).output().unwrap()
    }

    fn stdout(&mut self, expected: &str) {
        let output = self.run();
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
fn hello_program_sequences_output() {
    Fixture::new(include_str!("../../../examples/Hello.arem")).stdout("Hello\nArem\n");
}

#[test]
fn construction_is_deferred_and_actions_are_reusable() {
    Fixture::new("open Core.IO\nlet unused = print_line \"never\"\nlet action = print_line \"again\"\nlet main = let* _ = action in let* _ = action in pure ()")
        .stdout("again\nagain\n");
}

#[test]
fn continuation_is_not_called_until_execution_and_bind_is_not_lexical() {
    Fixture::new("open Core.IO\nlet bind = 42\nlet main = let* value = pure \"later\" in let strict = print_line \"not run\" in print_line value")
        .stdout("later\n");
    Fixture::new("open Core.IO\nlet unused = let* _ = pure () in let bad = 1 / 0 in pure ()\nlet main = pure ()")
        .stdout("");
}

#[test]
fn polymorphic_higher_order_helpers_and_partial_applications_are_typed() {
    Fixture::new("open Core.IO\nlet id x = x\nlet apply f x = f x\nlet choose a b = a\nlet first : Int -> String = choose \"hello\"\nlet main = let number = id 42 in let truth = id true in print_line (apply first number)")
        .stdout("hello\n");
    Fixture::new("open Core.IO\nlet keep message = let inner n = if n > 0 then message else \"empty\" in inner\nlet saved = keep \"λ\"\nlet main = let* f = pure saved in print_line (f 2)")
        .stdout("λ\n");
}

#[test]
fn local_polymorphic_functions_and_reusable_captures() {
    Fixture::new("open Core.IO\nlet make message = let id x = x in let* _ = pure (id true) in print_line (id message)\nlet action = make \"shared\"\nlet main = bind action (fun _ -> action)")
        .stdout("shared\nshared\n");
}

#[test]
fn nested_functions_capture_definition_site_values_even_after_shadowing() {
    Fixture::new("open Core.IO\nlet text = \"original\"\nlet show _ = print_line text\nlet text = \"shadowed\"\nlet make _ = let* _ = pure () in show ()\nlet action = make ()\nlet main = let* _ = action in action")
        .stdout("original\noriginal\n");
}

#[test]
fn conditions_and_boolean_operators_short_circuit() {
    Fixture::new("open Core.IO\nlet main = if (false && 1 / 0 = 0) || true then print_line \"safe\" else let unused = 1 / 0 in pure ()")
        .stdout("safe\n");
}

#[test]
fn typed_let_bind_parameters_do_not_leak_into_action_scope() {
    Fixture::new("open Core.IO\nlet text = \"outer\"\nlet main = let* (text : String) = pure text in print_line text")
        .stdout("outer\n");
    let error = Fixture::new("open Core.IO\nlet main = let* x = pure x in print_line x")
        .emit()
        .unwrap_err();
    assert!(error.contains("unbound value `x`"), "{error}");
    let error = Fixture::new("open Core.IO\nlet main = let* (x : Int) = pure true in pure ()")
        .emit()
        .unwrap_err();
    assert!(error.contains("type mismatch"), "{error}");
}

#[test]
fn actions_do_not_run_before_strict_initialization_finishes() {
    let output =
        Fixture::new("open Core.IO\nlet main = print_line \"never\"\nlet later = 1 / 0").run();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
}

#[test]
fn shared_dependency_initializers_are_emitted_once() {
    let mut fixture = Fixture::new(
        "open Left\nopen Right\nopen Core.IO\nlet main = let* _ = left () in right ()",
    );
    fixture.write("Left.arem", "open Shared\npub let left _ = action");
    fixture.write("Right.arem", "open Shared\npub let right _ = action");
    fixture.write(
        "Shared.arem",
        "open Core.IO\nlet marker = 81234567\npub let action = print_line \"shared\"",
    );
    assert_eq!(fixture.emit().unwrap().matches("81234567_i64").count(), 1);
    fixture.stdout("shared\nshared\n");
}

#[test]
fn emission_is_deterministic_and_failed_lowering_creates_no_output() {
    let source = include_str!("../../../examples/Hello.arem");
    assert_eq!(
        Fixture::new(source).emit().unwrap(),
        Fixture::new(source).emit().unwrap()
    );
    let fixture = Fixture::new("open Core.IO\nlet rec loop x = loop x\nlet main = loop ()");
    let output_path = fixture.root.join("must-not-exist.rs");
    let output = Command::new(env!("CARGO_BIN_EXE_aremc"))
        .arg("--emit-rust-bin")
        .arg(fixture.root.join("Main.arem"))
        .arg("-o")
        .arg(&output_path)
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    assert!(!output_path.exists());
    for modes in [
        ["--check", "--emit-rust-bin"],
        ["--emit-rust", "--emit-rust-bin"],
    ] {
        assert!(
            !Command::new(env!("CARGO_BIN_EXE_aremc"))
                .args(modes)
                .arg(fixture.root.join("Main.arem"))
                .output()
                .unwrap()
                .status
                .success()
        );
    }
}

#[test]
fn definition_site_shadowing_and_dependency_values_are_preserved() {
    let mut fixture =
        Fixture::new("open Dependency\nopen Core.IO\nlet text = \"wrong\"\nlet main = show ()");
    fixture.write(
        "Dependency.arem",
        "open Core.IO\nlet text = \"right\"\npub let show _ = print_line text",
    );
    fixture.stdout("right\n");
}

#[test]
fn unused_strict_initializers_are_not_discarded() {
    let output =
        Fixture::new("open Core.IO\nlet unused = 1 / 0\nlet main = print_line \"never\"").run();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("division by zero"));
}

#[test]
fn dependencies_initialize_before_importers_in_source_import_order() {
    let mut fixture = Fixture::new("open Z\nopen A\nopen Core.IO\nlet main = pure ()");
    fixture.write("Z.arem", "let fails_first = 1 / 0");
    fixture.write("A.arem", "let fails_second = 9223372036854775807 + 1");
    let output = fixture.run();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("division by zero"));
}

#[test]
fn invalid_actions_entrypoints_and_unimplemented_operators_are_diagnosed() {
    for (source, message) in [
        ("let helper x = x", "requires a main action"),
        (
            "open Core.IO\nlet main = let* x = 1 in pure ()",
            "Monad implementation",
        ),
        (
            "open Core.IO\nlet main = let* x = pure () in 1",
            "type mismatch",
        ),
        (
            "open Core.IO\nlet main = let+ x = pure () in pure x",
            "expected an identifier",
        ),
        ("let main = __io_pure ()", "unbound value"),
        ("open Core.IO\nlet main = __io_pure ()", "unbound value"),
        (
            "open Core.IO\nlet main = Core.IO.__io_pure ()",
            "unbound value",
        ),
        ("open Core.IO\nlet main = pure 1", "type mismatch"),
        (
            "open Core.IO\nlet rec loop x = loop x\nlet main = loop ()",
            "recursive function specialization",
        ),
        (
            "open Core.IO\nlet value = pure (fun x -> x)\nlet main = pure ()",
            "concrete type",
        ),
    ] {
        let error = Fixture::new(source).emit().unwrap_err();
        assert!(error.contains(message), "{source}\n{error}");
    }
}

#[test]
fn cli_emits_executable_rust_without_executing_or_overwriting() {
    let mut fixture = Fixture::new(include_str!("../../../examples/Hello.arem"));
    let output_path = fixture.root.join("out.rs");
    fixture.files.push(output_path.clone());
    let command = || {
        let mut command = Command::new(env!("CARGO_BIN_EXE_aremc"));
        command
            .arg("--emit-rust-bin")
            .arg(fixture.root.join("Main.arem"))
            .arg("-o")
            .arg(&output_path);
        command
    };
    let output = command().output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stdout.is_empty());
    assert_eq!(
        fs::read_to_string(&output_path).unwrap(),
        fixture.emit().unwrap()
    );
    let original = fs::read(&output_path).unwrap();
    assert!(!command().output().unwrap().status.success());
    assert_eq!(fs::read(&output_path).unwrap(), original);
    let output = Command::new(env!("CARGO_BIN_EXE_aremc"))
        .arg("--check")
        .arg(fixture.root.join("Main.arem"))
        .output()
        .unwrap();
    assert!(output.status.success());
    assert_eq!(output.stdout, b"main : IO<Unit>\n");
}

#[cfg(target_os = "linux")]
#[test]
fn output_errors_have_a_diagnostic_and_nonzero_exit() {
    let mut fixture = Fixture::new("open Core.IO\nlet main = print_line \"failure\"");
    let executable = fixture.compile();
    let output = Command::new(executable)
        .stdout(fs::File::options().write(true).open("/dev/full").unwrap())
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("unhandled exception"));
}

#[test]
fn any_library_can_declare_rust_calls_and_map_typed_errors() {
    let mut fixture = Fixture::new(
        "open Core.IO\nopen External\nlet main = catch (let* _ = read_var \"=\" in print_line \"never\") (fun (error : MissingEnv) -> print_line \"caught\")",
    );
    fixture.write("External.arem", "open Core.IO\npub foreign type MissingEnv = rust \"std::env::VarError\"\npub foreign read_var : String -> IO<String> = rust \"std::env::var\" throws MissingEnv");
    fixture.stdout("caught\n");
}

#[test]
fn typed_catch_preserves_unmatched_errors_and_handler_failures() {
    let source = "open Core.IO\nforeign type MissingEnv = rust \"std::env::VarError\"\nforeign read_var : String -> IO<String> = rust \"std::env::var\" throws MissingEnv\nlet bad = let* _ = read_var \"=\" in pure ()\nlet main = catch (catch bad (fun (error : IoError) -> print_line \"wrong\")) (fun (error : MissingEnv) -> print_line \"outer\")";
    Fixture::new(source).stdout("outer\n");
    let source = "open Core.IO\nforeign type MissingEnv = rust \"std::env::VarError\"\nforeign read_var : String -> IO<String> = rust \"std::env::var\" throws MissingEnv\nlet bad = let* _ = read_var \"=\" in pure ()\nlet main = catch (catch bad (fun (error : MissingEnv) -> bad)) (fun (error : MissingEnv) -> print_line \"recovered\")";
    Fixture::new(source).stdout("recovered\n");
    Fixture::new("open Core.IO\nlet main = catch (pure ()) (fun (error : IoError) -> let bad = 1 / 0 in pure ())")
        .stdout("");
}

#[test]
fn unsafe_runner_is_ordinary_source_and_explicitly_executes_actions() {
    Fixture::new("open Core.IO\nlet eager = unsafe_perform_io (print_line \"explicit unsafe execution\")\nlet main = print_line \"main\"")
        .stdout("explicit unsafe execution\nmain\n");
    let output = Fixture::new("open Core.IO\nlet main = catch (defer (fun _ -> let bad = 1 / 0 in ())) (fun (error : IoError) -> print_line \"not caught\")").run();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    assert!(!String::from_utf8_lossy(&output.stderr).contains("unhandled exception"));
}

#[test]
fn opaque_wrappers_and_source_defined_monad_bind_need_no_core_privileges() {
    let mut fixture = Fixture::new(
        "open Core.IO\nopen Boxed\nlet bind = 99\nlet result = let* text = wrap \"custom monad\" in wrap text\nlet main = print_line (unwrap result)",
    );
    fixture.write("Boxed.arem", "open Core.Monad\npub opaque type Box<'a> = Box of 'a\npub let wrap value = Box value\npub let unwrap value = match value with | Box payload -> payload\nlet pure value = wrap value\nlet bind action next = next (unwrap action)\nimpl<'a> Monad for Box<'a> { type Action<'a> = Box<'a>; let pure value = pure value; let bind action next = bind action next }");
    fixture.stdout("custom monad\n");
}

#[test]
fn opaque_constructors_are_not_available_for_construction_or_matching() {
    let mut fixture = Fixture::new("open Core.IO\nlet main = IO (fun _ -> ())");
    assert!(fixture.emit().unwrap_err().contains("unbound value `IO`"));
    fixture.write("Main.arem", "open Core.IO\nlet steal action = match action with | IO thunk -> thunk ()\nlet main = pure ()");
    assert!(fixture.emit().unwrap_err().contains("private constructor"));
    fixture.write("Main.arem", "open Core.IO\nlet IO thunk = defer thunk\nlet steal action = match action with | IO thunk -> thunk ()\nlet main = pure ()");
    assert!(fixture.emit().unwrap_err().contains("not a constructor"));
}

#[test]
fn foreign_calls_are_deferred_and_nonthrowing_rust_functions_work() {
    Fixture::new("open Core.IO\nforeign type MissingEnv = rust \"std::env::VarError\"\nforeign read_var : String -> IO<String> = rust \"std::env::var\" throws MissingEnv\nlet unused = read_var \"=\"\nlet main = pure ()")
        .stdout("");
    // String::len is a borrowed method and outside this initial bridge. A free
    // generic identity is a valid owned-argument function with no Result mapping.
    Fixture::new("open Core.IO\nforeign copy : String -> IO<String> = rust \"std::convert::identity\"\nlet main = let* text = copy \"owned\" in print_line text")
        .stdout("owned\n");
}

#[test]
fn file_write_errors_are_catchable_without_panicking() {
    Fixture::new(include_str!("../../../examples/Recover.arem"))
        .stdout("Recovered from a file-write error\n");
    let mut fixture = Fixture::new("");
    let file = fixture.root.join("created.txt");
    fixture.files.push(file.clone());
    let source = format!(
        "open Core.IO\nforeign write_file : String -> String -> IO<Unit> = rust \"std::fs::write\" throws IoError\nlet main = write_file {:?} \"written by Rust\"",
        file.to_str().unwrap()
    );
    fixture.write("Main.arem", &source);
    fixture.stdout("");
    assert_eq!(fs::read_to_string(file).unwrap(), "written by Rust");
}

#[cfg(target_os = "linux")]
#[test]
fn stdout_errors_can_be_recovered_by_typed_catch() {
    let mut fixture = Fixture::new(
        "open Core.IO\nlet main = catch (print_line \"failure\") (fun (error : IoError) -> pure ())",
    );
    let output = Command::new(fixture.compile())
        .stdout(fs::File::options().write(true).open("/dev/full").unwrap())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stderr.is_empty());
}

#[test]
fn declaration_errors_are_diagnosed_before_output() {
    for (source, message) in [
        (
            "open Core.IO\nforeign bad : Int -> Int = rust \"std::convert::identity\"\nlet main = pure ()",
            "must return",
        ),
        (
            "open Core.IO\nforeign bad : Int -> IO<Int> = rust \"anything(); injected()\"\nlet main = pure ()",
            "Rust paths",
        ),
        (
            "open Core.IO\nforeign bad : Int -> IO<Int> = rust \"anything\" throws Int\nlet main = pure ()",
            "foreign error type",
        ),
        (
            "open Core.IO\nlet main = catch (pure ()) (fun error -> pure ())",
            "concrete type",
        ),
        (
            "open Core.IO\ntype Bad<'a> = Bad of 'b\nlet main = pure ()",
            "undeclared type variable",
        ),
        (
            "open Core.IO\ntype Bad<'a> = Bad of Bad<'a>\nlet main = pure ()",
            "recursive type",
        ),
        (
            "open Core.IO\ntype Pair<'a, 'a> = Pair of 'a\nlet main = pure ()",
            "duplicate type parameter",
        ),
    ] {
        let error = Fixture::new(source).emit().unwrap_err();
        assert!(error.contains(message), "{source}\n{error}");
    }
}

#[test]
fn monad_methods_must_preserve_generic_signatures_and_family_coherence() {
    let prefix =
        "open Core.IO\nopen Core.Monad\ntype Box<'a> = Box of 'a\n";
    for (implementation, message) in [
        (
            "impl<'a> Monad for Box<'a> { type Action<'a> = Box<'a>; let pure (value : Int) = Box value; let bind action next = match action with | Box value -> next value }",
            "type mismatch",
        ),
        (
            "impl<'a> Monad for Box<'a> { type Action<'a> = Box<'a>; let pure value = Box value }",
            "missing trait",
        ),
        (
            "impl<'a> Monad for IO<'a> { type Action<'a> = IO<'a>; let pure value = pure value; let bind action next = bind action next }",
            "overlapping",
        ),
        (
            "impl<'a> Monad for Box<'a> { type Action<'a> = Box<Int>; let pure value = Box value; let bind action next = match action with | Box value -> next value }",
            "unchanged",
        ),
    ] {
        let source = format!("{prefix}{implementation}\nlet main = pure ()");
        let error = Fixture::new(&source).emit().unwrap_err();
        assert!(error.contains(message), "{source}\n{error}");
    }
}

#[test]
fn direct_monad_targets_have_no_marker_and_the_default_prelude_runs() {
    let source = aremc::stdlib::find(&["Core".into(), "IO".into()]).unwrap().source;
    assert!(source.contains("impl<'a> Monad for IO<'a> {"));
    assert!(!source.contains("IOMonad"));
    Fixture::new("open Core.IO\nlet main = if min (abs (-42)) 100 = 42 then print_line \"default prelude\" else pure ()")
        .stdout("default prelude\n");
    let error = Fixture::new("open Core.IO\nopen Core.Monad\ntype Marker = Marker\nimpl Monad for Marker { type Action<'a> = IO<'a>; let pure value = pure value; let bind action next = bind action next }\nlet main = pure ()").emit().unwrap_err();
    assert!(error.contains("not a separate marker"), "{error}");
}

#[test]
fn public_constructors_and_opaque_private_representations_compile() {
    let mut fixture = Fixture::new("open Core.IO\nopen Library\nlet text = match Box \"public constructor\" with | Box value -> value\nlet main = let* _ = print_line text in print_line (reveal (create \"hidden representation\"))");
    fixture.write("Library.arem", "pub type Box<'a> = Box of 'a\ntype Hidden = Hidden of String\npub opaque type Public = Public of Hidden\npub let create text = Public (Hidden text)\npub let reveal value = match value with | Public hidden -> match hidden with | Hidden text -> text");
    fixture.stdout("public constructor\nhidden representation\n");
}
