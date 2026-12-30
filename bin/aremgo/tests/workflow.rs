use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

fn aremgo(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_aremgo"))
        .current_dir(dir)
        // The only non-path sources in these fixtures are local file:// Git repositories.
        .env("CARGO_NET_OFFLINE", "false")
        .args(args)
        .output()
        .unwrap()
}

fn succeeds(output: Output) -> String {
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

fn write(dir: &Path, path: &str, contents: &str) {
    let path = dir.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, contents).unwrap();
}

fn git(dir: &Path, args: &[&str]) -> String {
    succeeds(
        Command::new("git")
            .current_dir(dir)
            .args([
                "-c",
                "user.name=Aremgo Test",
                "-c",
                "user.email=test@example.invalid",
            ])
            .args(args)
            .output()
            .unwrap(),
    )
    .trim()
    .into()
}

#[test]
fn scaffold_check_build_and_run_from_a_nested_directory() {
    let temporary = tempfile::tempdir().unwrap();
    let dir = temporary.path();
    succeeds(aremgo(dir, &["new", "hello-world"]));
    let root = dir.join("hello-world");
    let manifest = fs::read(root.join("Aremgo.toml")).unwrap();
    assert!(!aremgo(dir, &["new", "hello-world"]).status.success());
    assert_eq!(fs::read(root.join("Aremgo.toml")).unwrap(), manifest);
    let nested = root.join("src");
    succeeds(aremgo(&nested, &["check"]));
    let lock = fs::read(root.join("Aremgo.lock")).unwrap();
    assert!(succeeds(aremgo(&nested, &["build"])).is_empty());
    assert_eq!(succeeds(aremgo(&nested, &["run"])), "Hello, Arem!\n");
    assert_eq!(fs::read(root.join("Aremgo.lock")).unwrap(), lock);
    assert!(!root.join("Cargo.toml").exists());
    assert!(!root.join("Cargo.lock").exists());
    assert!(root.join("target/aremgo/cargo/src/main.rs").is_file());
}

#[test]
fn cargo_overlay_builds_relative_rust_targets_alongside_arem() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path();
    write(
        root,
        "Aremgo.toml",
        r#"
[package]
name = "app"

[cargo.package]
default-run = "example2"
build = "build.rs"

[cargo.dependencies]
helper = { path = "helper" }

[cargo.features]
default = ["sample"]
sample = []

[cargo.lib]
path = "src/native.rs"

[[cargo.bin]]
name = "example"
path = "src/main.rs"

[[cargo.bin]]
name = "example2"
path = "src/main2.rs"
"#,
    );
    write(
        root,
        "helper/Cargo.toml",
        "[package]\nname = 'helper'\nversion = '0.1.0'\nedition = '2024'\n",
    );
    write(root, "helper/src/lib.rs", "pub fn value() -> i32 { 42 }");
    write(
        root,
        "build.rs",
        "fn main() { println!(\"cargo:rustc-env=APP_CHECK=ready\"); }",
    );
    write(
        root,
        "src/main.rs",
        "fn main() { println!(\"{}\", helper::value()); }",
    );
    write(
        root,
        "src/main2.rs",
        "fn main() { println!(\"{} {}\", env!(\"APP_CHECK\"), cfg!(feature = \"sample\")); }\n\
         #[test] fn native_test() { assert_eq!(env!(\"APP_CHECK\"), \"ready\"); }",
    );
    write(
        root,
        "src/native.rs",
        "#[test] fn native_library_test() { }",
    );
    assert_eq!(succeeds(aremgo(root, &["run"])), "ready true\n");
    write(
        root,
        "src/Main.arem",
        "open Core.IO (pure)\nlet main = pure ()\ntest arem_test = ()",
    );
    succeeds(aremgo(root, &["build"]));
    let cargo: toml::Table =
        toml::from_str(&fs::read_to_string(root.join("target/aremgo/cargo/Cargo.toml")).unwrap())
            .unwrap();
    let bins = cargo["bin"].as_array().unwrap();
    assert_eq!(bins.len(), 3);
    assert_eq!(bins[0]["name"].as_str(), Some("example"));
    assert_eq!(
        bins[0]["path"].as_str().map(Path::new),
        Some(root.join("src/main.rs").as_path())
    );
    assert_eq!(bins[1]["name"].as_str(), Some("example2"));
    assert_eq!(bins[2]["name"].as_str(), Some("app"));
    assert_eq!(
        cargo["dependencies"]["helper"]["path"]
            .as_str()
            .map(Path::new),
        Some(root.join("helper").as_path())
    );
    assert!(!cargo.contains_key("cargo"));
    let tests = succeeds(aremgo(root, &["test"]));
    assert!(tests.contains("test native_test ... ok"), "{tests}");
    assert!(tests.contains("test native_library_test ... ok"), "{tests}");
    assert!(tests.contains("::arem_test ... ok"), "{tests}");
}

#[test]
fn old_rust_dependencies_get_a_migration_diagnostic() {
    let temporary = tempfile::tempdir().unwrap();
    write(
        temporary.path(),
        "Aremgo.toml",
        "[package]\nname = 'app'\n[rust-dependencies]\n",
    );
    let output = aremgo(temporary.path(), &["check"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("replaced by `[cargo.dependencies]`"));
}

#[test]
fn run_reports_capture_errors_at_the_arem_move() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path();
    write(root, "Aremgo.toml", "[package]\nname = 'curried-move'\n");
    write(
        root,
        "src/Main.arem",
        r#"
open Core.IO
open Alloc.String (from)
let consume (first : String) (_ : Unit) = first
let main =
  let _ = consume (String.from "owned") () in
  let _ = consume (String.from "again") () in
  pure ()
"#,
    );
    let output = aremgo(root, &["run"]);
    assert!(!output.status.success());
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert_eq!(
        stderr.matches("Main.arem:4:43: error[E0507]").count(),
        1,
        "{stderr}"
    );
    assert!(
        stderr.contains("cannot move out of `first`, a value captured by a reusable function"),
        "{stderr}"
    );
    assert!(stderr.contains("`fun once`"), "{stderr}");
    assert!(!stderr.contains("__value_"), "{stderr}");
    assert!(!stderr.contains("src/main.rs"), "{stderr}");
}

#[test]
fn standard_stream_handles_read_write_and_flush_in_sync_and_async() {
    let temporary = tempfile::tempdir().unwrap();
    let sync = r#"
open Alloc.String (from)
open Alloc.Vec (from_utf8_text, into_utf8_text)
open Core.IO
open Core.Result (Result (Ok, Err))
open Std.IO
open Test (assert_ok, assert_true)

let main =
  let* input = stdin () in
  let* (empty, input) = read_exact input 0u32 in
  let () = assert_true (assert_ok (into_utf8_text (assert_ok empty)) = "") in
  let* (first, input) = read_exact input 1u32 in
  let* (second, input) = read input 1u32 in
  let* (short, input) = read_exact input 1u32 in
  let () = assert_true (match short with | Err _ -> true | Ok _ -> false) in
  let* (eof, _) = read input 1u32 in
  let first = assert_ok (into_utf8_text (assert_ok first)) in
  let second = assert_ok (into_utf8_text (assert_ok second)) in
  let () = assert_true (assert_ok (into_utf8_text (assert_ok eof)) = "") in
  let* output = stdout () in
  let* (written, output) = write_all output (from_utf8_text first) in
  let () = assert_ok written in
  let* (flushed, _) = flush output in
  let () = assert_ok flushed in
  let* errors = stderr () in
  let* (written, errors) = write errors (from_utf8_text second) in
  let () = assert_ok written in
  let* (flushed, _) = flush errors in
  pure (assert_ok flushed)
"#;
    let asynchronous = r#"
open Alloc.String (from)
open Alloc.Vec (from_utf8_text, into_utf8_text)
open Core.IO
open Std.Async (runtime, block_on)
open Std.Async.IO
open Test (assert_ok, assert_true)

let main =
  let* started = runtime 1u32 in
  let rt = assert_ok started in
  let rt_ref = &rt in
  let* input = stdin () in
  let* first = block_on rt_ref (read input 1u32) in
  let (first, input) = assert_ok first in
  let* second = block_on rt_ref (read input 1u32) in
  let (second, input) = assert_ok second in
  let* eof = block_on rt_ref (read input 1u32) in
  let (eof, _) = assert_ok eof in
  let first = assert_ok (into_utf8_text (assert_ok first)) in
  let second = assert_ok (into_utf8_text (assert_ok second)) in
  let () = assert_true (assert_ok (into_utf8_text (assert_ok eof)) = "") in
  let* unused_output = stdout () in
  let _ = write unused_output (from_utf8_text (String.from "unpolled")) in
  let* output = stdout () in
  let* written = block_on rt_ref (write output (from_utf8_text first)) in
  let (result, output) = assert_ok written in
  let () = assert_ok result in
  let* flushed = block_on rt_ref (flush output) in
  let (result, _) = assert_ok flushed in
  let () = assert_ok result in
  let* errors = stderr () in
  let* written = block_on rt_ref (write errors (from_utf8_text second)) in
  let (result, errors) = assert_ok written in
  let () = assert_ok result in
  let* flushed = block_on rt_ref (flush errors) in
  let (result, _) = assert_ok flushed in
  pure (assert_ok result)
"#;
    for (name, source) in [("sync-streams", sync), ("async-streams", asynchronous)] {
        let root = temporary.path().join(name);
        write(
            &root,
            "Aremgo.toml",
            &format!("[package]\nname = '{name}'\n"),
        );
        write(&root, "src/Main.arem", source);
        let mut child = Command::new(env!("CARGO_BIN_EXE_aremgo"))
            .current_dir(&root)
            .env("CARGO_NET_OFFLINE", "true")
            .arg("run")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(b"io").unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success(), "{name}: {output:?}");
        assert_eq!(output.stdout, b"i");
        // Cargo's build messages may precede the program's stderr.
        assert!(output.stderr.ends_with(b"\no"), "{output:?}");
    }
}

#[test]
fn boxed_io_handles_can_switch_between_files_and_standard_streams() {
    let temporary = tempfile::tempdir().unwrap();
    let sync = r#"
open Alloc.String (from)
open Alloc.Vec (into_utf8_text, singleton)
open Core.IO
open Core.Result (Result, Result (Ok), is_err)
open Std.Fs (open_file, create_file, file_exists)
open Std.IO
open Test (assert_true, assert_ok)

let input (from_file : Bool) : IO<Result<Reader, IoError>> =
  if from_file then (
    let** source = open_file (String.from "input.txt") in
    let* handle = reader source in
    pure (Ok handle))
  else (
    let* stream = stdin () in
    let* handle = reader stream in
    pure (Ok handle))

let output (to_file : Bool) : IO<Writer> =
  if to_file then (let* file = create_file (String.from "output.txt") in writer (assert_ok file))
  else (let* stream = stdout () in writer stream)

let copy () : IO<Result<Unit, IoError>> =
  let** present = file_exists (String.from "input.txt") in
  let** absent = file_exists (String.from "absent.txt") in
  let () = assert_true (present && (if absent then false else true)) in
  let* invalid = file_exists (assert_ok (into_utf8_text (singleton 0u8))) in
  let () = assert_true (is_err (&invalid)) in
  let** source = input true in
  let* (data, source) = read source 1 in
  let* (eof, _) = read source 1 in
  let () = assert_true (assert_ok (into_utf8_text (assert_ok eof)) = "") in
  let* destination = output true in
  let* (written, destination) = write destination (assert_ok data) in
  let () = assert_ok written in
  let* (flushed, _) = flush destination in
  pure flushed

let main = let* result = copy () in pure (assert_ok result)
"#;
    let asynchronous = r#"
open Alloc.String (from)
open Alloc.Vec (into_utf8_text, singleton)
open Core.IO
open Core.Result (is_err)
open Std.Async (runtime, block_on)
open Std.Async.IO
open Std.Async.Fs (file_exists)
open Std.Fs (File, open_file, create_file)
open Test (assert_true, assert_ok)

foreign type AsyncFile = rust "tokio::fs::File"
foreign as_async : File -> IO<AsyncFile> = rust "tokio::fs::File::from_std"

let input (from_file : Bool) : IO<Reader> =
  if from_file then (
    let* file = open_file (String.from "input.txt") in
    let* file = as_async (assert_ok file) in reader file)
  else (let* stream = stdin () in reader stream)

let output (to_file : Bool) : IO<Writer> =
  if to_file then (
    let* file = create_file (String.from "output.txt") in
    let* file = as_async (assert_ok file) in writer file)
  else (let* stream = stdout () in writer stream)

let main =
  let* rt = runtime 1 in
  let rt = assert_ok rt in
  let runtime_ref = &rt in
  let* present = block_on runtime_ref (file_exists (String.from "input.txt")) in
  let* absent = block_on runtime_ref (file_exists (String.from "absent.txt")) in
  let* invalid = block_on runtime_ref (file_exists (assert_ok (into_utf8_text (singleton 0u8)))) in
  let () = assert_true (assert_ok (assert_ok present)) in
  let () = assert_true (if assert_ok (assert_ok absent) then false else true) in
  let invalid = assert_ok invalid in
  let () = assert_true (is_err (&invalid)) in
  let* source = input true in
  let* first = block_on runtime_ref (read source 1) in
  let (data, source) = assert_ok first in
  let* second = block_on runtime_ref (read source 1) in
  let (eof, _) = assert_ok second in
  let () = assert_true (assert_ok (into_utf8_text (assert_ok eof)) = "") in
  let* destination = output true in
  let* written = block_on runtime_ref (write destination (assert_ok data)) in
  let (written, destination) = assert_ok written in
  let () = assert_ok written in
  let* flushed = block_on runtime_ref (flush destination) in
  let (flushed, _) = assert_ok flushed in
  pure (assert_ok flushed)
"#;
    for (name, source) in [("boxed-sync", sync), ("boxed-async", asynchronous)] {
        let root = temporary.path().join(name);
        write(
            &root,
            "Aremgo.toml",
            &format!("[package]\nname = '{name}'\n"),
        );
        write(&root, "src/Main.arem", source);
        write(&root, "input.txt", "x");
        succeeds(
            Command::new(env!("CARGO_BIN_EXE_aremgo"))
                .current_dir(&root)
                .env("CARGO_NET_OFFLINE", "true")
                .arg("run")
                .output()
                .unwrap(),
        );
        assert_eq!(fs::read(root.join("output.txt")).unwrap(), b"x");
    }
}

#[test]
fn external_rust_macros_expand_in_aremgos_executable_and_native_library() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path();
    write(
        root,
        "macros/Cargo.toml",
        "[package]\nname = 'fixture-macros'\nversion = '0.1.0'\nedition = '2024'\n\
         [dependencies]\nfixture-proc = { path = '../proc' }\n",
    );
    write(
        root,
        "macros/src/lib.rs",
        "pub use fixture_proc::*;\n#[macro_export]\nmacro_rules! forty { () => { 40i32 }; }\n",
    );
    write(
        root,
        "proc/Cargo.toml",
        "[package]\nname = 'fixture-proc'\nversion = '0.1.0'\nedition = '2024'\n\
         [lib]\nproc-macro = true\n",
    );
    write(
        root,
        "proc/src/lib.rs",
        r#"
use proc_macro::TokenStream;

#[proc_macro_derive(Verify, attributes(bridge))]
pub fn verify(item: TokenStream) -> TokenStream {
    assert!(item.to_string().contains("payload"), "missing derive helper attribute");
    TokenStream::new()
}

#[proc_macro_attribute]
pub fn checked(args: TokenStream, item: TokenStream) -> TokenStream {
    assert_eq!(args.to_string(), "format(v1, [literal])");
    item
}

#[proc_macro]
pub fn is_default(args: TokenStream) -> TokenStream {
    format!("{{ fn check<T: Default + PartialEq>(value: T) -> bool {{
        value == T::default()
    }} check({args}) }}").parse().unwrap()
}
"#,
    );
    let dependencies =
        "[dependencies]\ndemo_macros = { package = 'fixture-macros', path = '../macros' }\n";
    let app = root.join("app");
    write(
        &app,
        "Aremgo.toml",
        &format!(
            "[package]\nname = 'app'\n{}",
            dependencies.replace("[dependencies]", "[cargo.dependencies]")
        ),
    );
    write(
        &app,
        "src/Data.arem",
        r#"
#[rust("demo_macros::checked", "format(v1, [literal])")]
#[derive("demo_macros::Verify", "core::default::Default", "core::cmp::PartialEq")]
pub type Packet = { #[rust("bridge", "name = \"payload\"")] pub value : I32 }

#[derive("demo_macros::Verify")]
pub type Event = | #[rust("bridge", "name = \"payload\"")] Empty

foreign pure macro is_default = rust "demo_macros::is_default"
foreign pure macro forty = rust "demo_macros::forty"
pub let validates (packet : Packet) = (is_default packet : Bool)
pub let answer (_ : Unit) = (forty : I32) + 2
"#,
    );
    write(
        &app,
        "src/Main.arem",
        "open Alloc.String (from)\nopen Data\nopen Std.IO (print_line_or_panic)\nlet main = if validates { value = 0 } && answer () = 42 then print_line_or_panic (String.from \"external macros worked\") else print_line_or_panic (String.from \"wrong result\")",
    );
    succeeds(aremgo(&app, &["check"]));
    assert_eq!(succeeds(aremgo(&app, &["run"])), "external macros worked\n");

    let checked = aremc::project::check_file(&app.join("src/Data.arem"), None).unwrap();
    let native = root.join("native");
    write(
        &native,
        "Cargo.toml",
        &format!("[package]\nname = 'native'\nversion = '0.1.0'\nedition = '2024'\n{dependencies}"),
    );
    write(
        &native,
        "src/lib.rs",
        &aremc::codegen::emit_rust_no_std(&checked).unwrap(),
    );
    write(
        &native,
        "tests/consumer.rs",
        "#[test]\nfn uses_expansions() {\n\
         assert!(native::validates(native::Packet::default()));\n\
         assert_eq!(native::answer(()), 42);\n}\n",
    );
    succeeds(
        Command::new("cargo")
            .current_dir(&native)
            .args(["test", "--offline"])
            .output()
            .unwrap(),
    );

    let entry = app.join("src/Data.arem").canonicalize().unwrap();
    let overlay = fs::read_to_string(&entry).unwrap().replacen(
        "demo_macros::Verify",
        "demo_macros::Missing",
        1,
    );
    let document = aremgo::DocumentProject::load(&entry).unwrap();
    let checked = document
        .check(&[(entry.clone(), overlay.clone())].into())
        .unwrap();
    let generated = aremc::executable::emit_mapped_rust_check(&checked).unwrap();
    let diagnostics = aremgo::RustWorkspace::default()
        .check(&document, &generated)
        .unwrap();
    assert!(diagnostics.iter().any(|diagnostic| {
        diagnostic.message.contains("Missing")
            && diagnostic.origin(&generated).is_some_and(|(path, span)| {
                path == entry && overlay[span.start..span.end].contains("pub type Packet")
            })
    }));
}

#[test]
fn std_project_vendors_rust_dependencies_for_an_offline_build_and_test() {
    let temporary = tempfile::tempdir().unwrap();
    let dir = temporary.path();
    let upstream = dir.join("upstream");
    write(
        &upstream,
        "Cargo.toml",
        "[package]\nname = 'std-helper'\nversion = '0.1.0'\nedition = '2024'\n\
         [dependencies]\nstd-leaf = { path = 'leaf' }\n",
    );
    write(
        &upstream,
        "src/lib.rs",
        "pub fn answer() -> i32 { std_leaf::ANSWER }\n",
    );
    write(
        &upstream,
        "leaf/Cargo.toml",
        "[package]\nname = 'std-leaf'\nversion = '0.1.0'\nedition = '2024'\n",
    );
    write(
        &upstream,
        "leaf/src/lib.rs",
        "pub const ANSWER: i32 = 42;\n",
    );
    git(&upstream, &["init", "-q"]);
    git(&upstream, &["add", "."]);
    git(
        &upstream,
        &["commit", "-qm", "Rust dependency and its subcrate"],
    );

    let project = dir.join("Std");
    write(
        &project,
        "Aremgo.toml",
        &format!(
            "[package]\nname = 'arem-std'\nbundle = 'Std'\n\
             [cargo.dependencies]\nstd-helper = {{ git = 'file://{}' }}\n",
            upstream.display()
        ),
    );
    write(&project, "src/Std.arem", "-- Namespace root\n");
    write(
        &project,
        "src/Example/Rust.arem",
        "open Core.IO\npub foreign answer : Unit -> IO<I32> = rust \"std_helper::answer\"\n",
    );
    write(
        &project,
        "tests/answer.arem",
        "open Core.IO\nopen Std.Example.Rust\n\
         foreign pure macro eq = rust \"core::assert_eq\"\n\
         test uses_vendored_rust = let* n = answer () in pure (eq n 42 : Unit)\n",
    );
    let config = succeeds(aremgo(&project, &["vendor"]));
    assert!(project.join("vendor/std-helper-0.1.0").is_dir());
    assert!(project.join("vendor/std-leaf-0.1.0").is_dir());
    write(&project, ".cargo/config.toml", &config);
    fs::rename(&upstream, dir.join("unavailable")).unwrap();
    let offline = |command| {
        Command::new(env!("CARGO_BIN_EXE_aremgo"))
            .current_dir(&project)
            .env("CARGO_NET_OFFLINE", "true")
            .env("CARGO_HOME", dir.join("empty-cargo-home"))
            .arg(command)
            .output()
            .unwrap()
    };
    let lock = fs::read(project.join("Aremgo.lock")).unwrap();
    succeeds(offline("build"));
    assert!(
        !fs::read_to_string(project.join("target/aremgo/cargo/Cargo.toml"))
            .unwrap()
            .contains("std-helper")
    );
    assert!(succeeds(offline("test")).contains("test uses_vendored_rust ... ok"));
    assert_eq!(fs::read(project.join("Aremgo.lock")).unwrap(), lock);
}

#[test]
fn bundled_std_links_only_used_crates_without_a_cargo_cache() {
    let temporary = tempfile::tempdir().unwrap();
    let app = temporary.path();
    write(app, "Aremgo.toml", "[package]\nname = 'app'\n");
    let imports = "open Core.IO (pure)\nopen Std.IO (print_line_or_panic)\n\
                   open Std.Regexp (compile)\nopen Std.Crypto.Hash.Sha2\n";
    let run = || {
        succeeds(
            Command::new(env!("CARGO_BIN_EXE_aremgo"))
                .current_dir(app)
                .env("CARGO_NET_OFFLINE", "true")
                .env("CARGO_HOME", app.join("empty-cargo-home"))
                .arg("run")
                .output()
                .unwrap(),
        )
    };
    let dependencies = || {
        let manifest = fs::read_to_string(app.join("target/aremgo/cargo/Cargo.toml")).unwrap();
        toml::from_str::<toml::Table>(&manifest).unwrap()["dependencies"]
            .as_table()
            .unwrap()
            .clone()
    };
    write(
        app,
        "src/Main.arem",
        &format!("{imports}let main = print_line_or_panic \"hello\"\n"),
    );
    assert_eq!(run(), "hello\n");
    assert!(dependencies().is_empty());

    write(
        app,
        "src/Main.arem",
        &format!(
            "{imports}open Alloc.String (from)\nlet main = let _ = compile (String.from \"^hello$\") in print_line_or_panic \"regex linked\"\n"
        ),
    );
    assert_eq!(run(), "regex linked\n");
    assert_eq!(dependencies().keys().collect::<Vec<_>>(), vec!["regex"]);
    let lock = fs::read_to_string(app.join("Aremgo.lock")).unwrap();
    assert!(lock.contains("name = \"regex\""));
    assert!(!lock.contains("name = \"sha2\""));

    write(
        app,
        "src/Main.arem",
        "open Alloc.String (from)\nopen Core.IO\nopen Std.IO (print_line_or_panic)\nopen Std.Crypto.Aead.XChaCha (generate_key)\nopen Test (assert_ok)\nlet main = let* result = generate_key () in let _ = assert_ok result in print_line_or_panic (String.from \"xchacha linked\")\n",
    );
    assert_eq!(run(), "xchacha linked\n");
    assert_eq!(
        dependencies().keys().collect::<Vec<_>>(),
        vec!["aead", "chacha20poly1305", "getrandom", "zeroize"]
    );

    write(
        app,
        "src/Main.arem",
        &format!("{imports}let main = pure ()\n"),
    );
    assert_eq!(run(), "");
    assert!(dependencies().is_empty());
    assert!(
        !fs::read_to_string(app.join("Aremgo.lock"))
            .unwrap()
            .contains("name = \"regex\"")
    );
}

#[test]
fn cargo_targets_select_their_own_rust_dependencies() {
    let temporary = tempfile::tempdir().unwrap();
    let app = temporary.path();
    write(
        app,
        "Aremgo.toml",
        "[package]\nname = 'app'\n[dependencies]\nSupport = { path = 'support' }\n",
    );
    write(
        app,
        "support/Aremgo.toml",
        "[package]\nname = 'support'\n[cargo.dependencies]\n\
         missing = { path = 'does-not-exist' }\n\
         test-helper = { package = 'helper', path = '../helper' }\n",
    );
    write(app, "support/src/Support.arem", "pub let answer = 42");
    write(
        app,
        "helper/Cargo.toml",
        "[package]\nname = 'helper'\nversion = '0.1.0'\nedition = '2024'\n",
    );
    write(app, "helper/src/lib.rs", "pub fn value() -> i32 { 42 }\n");
    write(
        app,
        "src/Main.arem",
        "open Core.IO (IO, pure)\nforeign test_value : Unit -> IO<I32> = rust \"test_helper::value\"\n\
         let main = pure ()\n\
         foreign pure macro assert = rust \"core::assert\"\n\
         test links_a_unit_test_dependency = let* x = test_value () in pure (assert (x = 42) : Unit)\n",
    );
    let manifest_path = app.join("target/aremgo/cargo/Cargo.toml");
    succeeds(aremgo(app, &["build"]));
    assert!(
        !fs::read_to_string(&manifest_path)
            .unwrap()
            .contains("test-helper")
    );
    succeeds(aremgo(app, &["test"]));
    let manifest = fs::read_to_string(&manifest_path).unwrap();
    assert!(manifest.contains("test-helper"));
    assert!(!manifest.contains("missing"));
    let lock: toml::Table =
        toml::from_str(&fs::read_to_string(app.join("Aremgo.lock")).unwrap()).unwrap();
    assert!(!lock["cargo_lock"].as_str().unwrap().contains("helper"));
    assert!(lock["test_cargo_lock"].as_str().unwrap().contains("helper"));
    write(
        app,
        "support/Aremgo.toml",
        "[package]\nname = 'support'\n[cargo.dependencies]\n\
         test-helper = { package = 'helper', path = '../helper', arem-keep = true }\n",
    );
    succeeds(aremgo(app, &["build"]));
    let manifest = fs::read_to_string(&manifest_path).unwrap();
    assert!(manifest.contains("test-helper"));
    assert!(!manifest.contains("arem-keep"));
}

#[test]
fn workspace_selects_members_and_shares_build_state() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path();
    write(
        root,
        "Aremgo.toml",
        r#"
[workspace]
members = ["apps/*", "shared"]
exclude = ["apps/ignored"]
default-members = ["apps/first"]
"#,
    );
    write(root, "apps/ignored/Aremgo.toml", "invalid manifest");
    write(root, "shared/Aremgo.toml", "[package]\nname = 'shared'\n");
    write(
        root,
        "shared/src/Message.arem",
        "open Alloc.String (from)\npub let greeting (_ : Unit) = (String.from \"workspace hello\")\n",
    );
    write(root, "shared/src/Checks.arem", "test library_unit = ()\n");
    write(
        root,
        "apps/first/Aremgo.toml",
        r#"
[package]
name = "first"
[dependencies]
Shared = { path = "../../shared" }
"#,
    );
    write(
        root,
        "apps/first/src/Main.arem",
        "open Shared.Message\nopen Std.Print (line_or_panic)\n\
         let main = line_or_panic (greeting ())\n",
    );
    write(
        root,
        "apps/second/Aremgo.toml",
        "[package]\nname = 'second'\n",
    );
    write(
        root,
        "apps/second/src/Main.arem",
        "open Alloc.String (from)\nopen Std.Print (line_or_panic)\nlet main = line_or_panic (String.from \"second\")\n",
    );

    assert_eq!(succeeds(aremgo(root, &["run"])), "workspace hello\n");
    assert_eq!(
        succeeds(aremgo(root, &["run", "-p", "second", "--release"])),
        "second\n"
    );
    assert_eq!(
        succeeds(aremgo(&root.join("apps/second/src"), &["run"])),
        "second\n"
    );
    assert!(root.join("target/aremgo/build/release/second").is_file());
    succeeds(aremgo(root, &["check", "--workspace"]));
    let output = succeeds(aremgo(root, &["test", "--workspace"]));
    assert!(output.contains("library_unit ... ok"), "{output}");
    let lock: toml::Table =
        toml::from_str(&fs::read_to_string(root.join("Aremgo.lock")).unwrap()).unwrap();
    for (name, member) in [
        ("first", "apps/first"),
        ("second", "apps/second"),
        ("shared", "shared"),
    ] {
        assert!(lock["members"].get(name).is_some());
        assert!(!root.join(member).join("Aremgo.lock").exists());
        assert!(!root.join(member).join("target").exists());
    }
    let entry = root
        .join("apps/first/src/Main.arem")
        .canonicalize()
        .unwrap();
    let editor = aremgo::DocumentProject::load(&entry).unwrap();
    let modules = editor.importable_modules(&Default::default());
    assert!(
        modules
            .iter()
            .any(|module| module.name == ["Shared", "Message"])
    );
    let output = aremgo(root, &["run", "--workspace"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("requires one package"));
}

#[test]
fn root_packages_and_workspace_default_members_are_distinct() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path();
    write(
        root,
        "Aremgo.toml",
        "[package]\nname = 'app'\n[workspace]\nmembers = ['other']\n",
    );
    write(
        root,
        "src/Main.arem",
        "open Alloc.String (from)\nopen Std.Print (line_or_panic)\nlet main = line_or_panic (String.from \"root\")\n",
    );
    write(root, "other/Aremgo.toml", "[package]\nname = 'other'\n");
    write(
        root,
        "other/src/Main.arem",
        "open Core.IO\nlet main = pure ()\n",
    );
    assert_eq!(succeeds(aremgo(root, &["run"])), "root\n");
    assert!(root.join("target/aremgo/build/debug/app").is_file());
    assert!(!root.join("target/aremgo/build/debug/other").exists());
    let output = aremgo(root, &["build", "-p", "unknown"]);
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("no workspace package named `unknown`")
    );
}

#[test]
fn git_dependencies_are_scoped_transitive_and_pinned_alongside_rust_dependencies() {
    let temporary = tempfile::tempdir().unwrap();
    let dir = temporary.path();
    let leaf = dir.join("leaf");
    write(&leaf, "Aremgo.toml", "[package]\nname = 'leaf'\n");
    write(
        &leaf,
        "src/Text.arem",
        "open Alloc.String (from)\npub let text (_ : Unit) = (String.from \"pinned\")\n",
    );
    git(&leaf, &["init", "-q", "-b", "stable"]);
    git(&leaf, &["add", "."]);
    git(&leaf, &["commit", "-qm", "original"]);
    let original = git(&leaf, &["rev-parse", "HEAD"]);

    let middle = dir.join("middle");
    write(
        &middle,
        "Aremgo.toml",
        &format!(
            "[package]\nname = 'middle'\n[dependencies]\nLeaf = {{ git = 'file://{}', branch = 'stable' }}\n[cargo.dependencies]\nhelper = {{ path = 'helper' }}\n",
            leaf.display()
        ),
    );
    write(
        &middle,
        "src/Text.arem",
        "open Leaf.Text\nopen Local (combine)\npub let message (_ : Unit) = combine (text ())\n",
    );
    write(
        &middle,
        "src/Local.arem",
        "open Core.IO\npub foreign combine : String -> IO<String> = rust \"helper::combine\"\n",
    );
    write(
        &middle,
        "helper/Cargo.toml",
        "[package]\nname = 'helper'\nversion = '0.1.0'\nedition = '2024'\n",
    );
    write(
        &middle,
        "helper/src/lib.rs",
        "pub fn combine(mut text: String) -> String { text.push_str(\" + Rust\"); text }\n",
    );
    git(&middle, &["init", "-q", "-b", "main"]);
    git(&middle, &["add", "."]);
    git(&middle, &["commit", "-qm", "middle"]);
    git(&middle, &["tag", "v1"]);
    let middle_commit = git(&middle, &["rev-parse", "HEAD"]);

    succeeds(aremgo(dir, &["new", "app"]));
    let app = dir.join("app");
    write(
        &app,
        "Aremgo.toml",
        &format!(
            "[package]\nname = 'app'\n[dependencies]\nMiddle = {{ git = 'file://{}', tag = 'v1' }}\n[cargo.dependencies]\ncli_args = {{ package = 'cli-helper', git = 'file://{}', branch = 'stable' }}\n",
            middle.display(),
            dir.join("cli_args").display()
        ),
    );
    let cli_args = dir.join("cli_args");
    write(
        &cli_args,
        "Cargo.toml",
        "[package]\nname = 'cli-helper'\nversion = '0.1.0'\nedition = '2024'\n",
    );
    write(
        &cli_args,
        "src/lib.rs",
        "pub fn suffix(mut text: String) -> String { text += &std::env::args().nth(1).unwrap(); text }\n",
    );
    git(&cli_args, &["init", "-q", "-b", "stable"]);
    git(&cli_args, &["add", "."]);
    git(&cli_args, &["commit", "-qm", "Rust Git dependency"]);
    let rust_commit = git(&cli_args, &["rev-parse", "HEAD"]);
    let source = "open Middle.Text\nopen Core.IO\nopen Std.IO (print_line_or_panic)\nforeign suffix : String -> IO<String> = rust \"cli_args::suffix\"\nlet main = let* text = message () in let* line = suffix text in print_line_or_panic line\n";
    write(&app, "src/Main.arem", source);
    assert_eq!(
        succeeds(aremgo(&app, &["run", "--", " + args"])),
        "pinned + Rust + args\n"
    );
    let lock = fs::read_to_string(app.join("Aremgo.lock")).unwrap();
    for item in [
        &original,
        &middle_commit,
        &rust_commit,
        "helper",
        "cli-helper",
    ] {
        assert!(lock.contains(item), "{lock}");
    }
    write(
        &leaf,
        "src/Text.arem",
        "open Alloc.String (from)\npub let text (_ : Unit) = (String.from \"new\")\n",
    );
    git(&leaf, &["commit", "-qam", "move branch"]);
    fs::remove_dir_all(app.join("target/aremgo/git")).unwrap();
    assert_eq!(
        succeeds(aremgo(&app, &["run", "--", " + args"])),
        "pinned + Rust + args\n"
    );
    assert_eq!(fs::read_to_string(app.join("Aremgo.lock")).unwrap(), lock);
    write(
        &app,
        "tests/dependencies.arem",
        "open Alloc.String (from)\nopen Middle.Text\nopen Core.IO\nforeign pure macro eq = rust \"core::assert_eq\"\ntest imports_dependencies = let* text = message () in pure (eq text (String.from \"pinned + Rust\") : Unit)\n",
    );
    let stdout = succeeds(aremgo(&app, &["test"]));
    assert!(
        stdout.contains("test imports_dependencies ... ok"),
        "{stdout}"
    );
    let after_test = fs::read_to_string(app.join("Aremgo.lock")).unwrap();
    let before_lock: toml::Table = toml::from_str(&lock).unwrap();
    let after_lock: toml::Table = toml::from_str(&after_test).unwrap();
    assert_eq!(before_lock["cargo_lock"], after_lock["cargo_lock"]);
    assert_eq!(before_lock["git"], after_lock["git"]);
    assert!(
        after_lock
            .get("test_cargo_lock")
            .unwrap_or(&after_lock["cargo_lock"])
            .as_str()
            .unwrap()
            .contains("cli-helper")
    );
    let entry = app.join("src/Main.arem").canonicalize().unwrap();
    let editor = aremgo::DocumentProject::load(&entry).unwrap();
    let checked = editor.check(&Default::default()).unwrap();
    assert!(
        checked
            .entry()
            .bindings
            .iter()
            .any(|binding| binding.name == "main")
    );
    let rust = aremc::executable::emit_mapped_rust_check(&checked).unwrap();
    let mut workspace = aremgo::RustWorkspace::default();
    assert!(workspace.check(&editor, &rust).unwrap().is_empty());
    let probe = aremc::infer::COMPLETION_PROBE;
    let buffer = source.replace("message ()", &format!("Middle.Text.{probe} ()"));
    let start = buffer.find(probe).unwrap();
    let completions = editor
        .complete(
            &[(entry.clone(), buffer)].into(),
            aremc::lexer::Span {
                start,
                end: start + probe.len(),
            },
        )
        .unwrap();
    assert!(completions.iter().any(|item| item.name == "message"));
    let modules = editor.importable_modules(&Default::default());
    let middle = modules
        .iter()
        .find(|module| module.name == ["Middle", "Text"])
        .unwrap();
    assert!(
        !modules
            .iter()
            .any(|module| module.name.first().is_some_and(|name| name == "Leaf"))
    );
    let exported = editor.module_values(&Default::default(), middle, "mes");
    assert_eq!(exported.len(), 1);
    assert_eq!(exported[0].name, "message");
    assert_eq!(
        fs::read_to_string(app.join("Aremgo.lock")).unwrap(),
        after_test
    );
    write(&app, "src/Main.arem", &format!("open Leaf.Text\n{source}"));
    let error = aremgo(&app, &["check"]);
    assert!(!error.status.success());
    assert!(String::from_utf8_lossy(&error.stderr).contains("cannot load module `Leaf.Text`"));
}

#[test]
fn editor_check_reports_uncached_dependencies_without_build_artifacts() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().canonicalize().unwrap();
    write(
        &root,
        "Aremgo.toml",
        "[package]\nname = 'app'\n[dependencies]\nMissing = { git = 'file:///does-not-exist' }\n",
    );
    write(
        &root,
        "src/Main.arem",
        "open Missing.Values\nlet answer = 42",
    );
    let error =
        aremgo::check_document(&root.join("src/Main.arem"), &Default::default()).unwrap_err();
    assert!(
        error
            .diagnostic
            .message
            .contains("run `aremgo check` first"),
        "{error}"
    );
    assert!(!root.join("target").exists());
    assert!(!root.join("Aremgo.lock").exists());
}

#[test]
fn runs_named_tests_without_a_main_and_propagates_test_failure() {
    let temporary = tempfile::tempdir().unwrap();
    let dir = temporary.path();
    succeeds(aremgo(dir, &["new", "app"]));
    let root = dir.join("app");
    write(
        &root,
        "src/Main.arem",
        "foreign pure macro assert_eq = rust \"core::assert_eq\"\n\
         test passes = (assert_eq (40 + 2) 42 : Unit)\n\
         test fails = (assert_eq 0 1 : Unit)\n",
    );
    let stdout = succeeds(aremgo(&root.join("src"), &["test", "--", "passes"]));
    assert!(stdout.contains("::tests::passes ... ok"), "{stdout}");
    assert!(root.join("Aremgo.lock").is_file());

    let output = aremgo(&root, &["test", "--", "fails"]);
    assert!(!output.status.success(), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stdout).contains("::tests::fails ... FAILED"));
}

#[test]
fn runs_unit_and_integration_tests_as_separate_cargo_targets() {
    let temporary = tempfile::tempdir().unwrap();
    let dir = temporary.path();
    succeeds(aremgo(dir, &["new", "app"]));
    let root = dir.join("app");
    write(
        &root,
        "src/Main.arem",
        "open Arithmetic\n\
         test unit_here = if answer () = 42 then () else ()\n",
    );
    write(
        &root,
        "src/Arithmetic.arem",
        "pub let answer (_ : Unit) = 42\ntest arithmetic_unit = ()\n",
    );
    write(
        &root,
        "tests/Common/Helpers.arem",
        "pub let expected (_ : Unit) = 42\ntest helper_only = ()\n",
    );
    write(
        &root,
        "tests/answer.arem",
        "open Arithmetic\nopen Common.Helpers\n\
         foreign pure macro eq = rust \"core::assert_eq\"\n\
         test checks_answer = (eq (answer ()) (expected ()) : Unit)\n",
    );
    write(&root, "tests/another.arem", "test checks_another_file = ()");
    write(&root, "tests/fixture.txt", "ordinary fixture contents");
    let stdout = succeeds(aremgo(&root.join("tests"), &["test"]));
    for name in [
        "unit_here",
        "arithmetic_unit",
        "checks_answer",
        "checks_another_file",
    ] {
        assert_eq!(
            stdout.matches(&format!("{name} ... ok")).count(),
            1,
            "{stdout}"
        );
    }
    assert!(!stdout.contains("helper_only"), "{stdout}");
    let generated = root.join("target/aremgo/cargo/integration-tests/answer.rs");
    let rust = fs::read_to_string(generated).unwrap();
    assert!(rust.contains("#[test]\nfn r#checks_answer()"), "{rust}");
    assert!(!rust.contains("mod tests"), "{rust}");

    write(
        &root,
        "tests/another.arem",
        "foreign pure macro eq = rust \"core::assert_eq\"\ntest integration_fails = (eq 0 1 : Unit)",
    );
    let output = aremgo(&root, &["test", "--", "integration_fails"]);
    assert!(!output.status.success(), "{output:?}");
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(
        stdout.contains("test integration_fails ... FAILED"),
        "{stdout}"
    );
    assert!(!stdout.contains("unit_here"), "{stdout}");

    fs::remove_file(root.join("tests/another.arem")).unwrap();
    let stdout = succeeds(aremgo(&root, &["test"]));
    assert!(!stdout.contains("integration_fails"), "{stdout}");
    assert!(stdout.contains("test checks_answer ... ok"), "{stdout}");
}

#[test]
fn failures_keep_the_lock_and_propagate_cargo_and_program_status() {
    let temporary = tempfile::tempdir().unwrap();
    let dir = temporary.path();
    succeeds(aremgo(dir, &["new", "app"]));
    let app = dir.join("app");
    succeeds(aremgo(&app, &["check"]));
    let lock_path = app.join("Aremgo.lock");
    let lock = fs::read(&lock_path).unwrap();
    write(
        &app,
        "Aremgo.toml",
        "[package]\nname = 'app'\n[dependencies]\nBad = { git = 'unused', branch = 'main', tag = 'v1' }\n",
    );
    let error = aremgo(&app, &["check"]);
    assert!(!error.status.success());
    assert!(String::from_utf8_lossy(&error.stderr).contains("at most one"));
    assert_eq!(fs::read(&lock_path).unwrap(), lock);

    write(
        &app,
        "Aremgo.toml",
        "[package]\nname = 'app'\n[cargo.dependencies]\nthis-crate-does-not-exist = { path = 'missing' }\n",
    );
    write(&app, "missing/Cargo.toml", "invalid cargo manifest");
    write(
        &app,
        "src/Main.arem",
        "open Core.IO (IO)\nforeign use_missing : Unit -> IO<Unit> = rust \"this_crate_does_not_exist::run\"\n\
         let main = use_missing ()\n",
    );
    let error = aremgo(&app, &["build"]);
    assert_eq!(error.status.code(), Some(101), "{error:?}");
    assert_eq!(fs::read(&lock_path).unwrap(), lock);

    write(&app, "Aremgo.toml", "[package]\nname = 'app'\n");
    write(
        &app,
        "src/Main.arem",
        "open Core.IO\nforeign stop : I32 -> IO<Unit> = rust \"std::process::exit\"\nlet main = stop 23\n",
    );
    let output = aremgo(&app, &["run"]);
    assert_eq!(output.status.code(), Some(23), "{output:?}");
}
