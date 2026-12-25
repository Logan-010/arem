use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
mod support;

use aremc::codegen::emit_rust;
use aremc::project::{ProjectError, check_file};

static NEXT_DIRECTORY: AtomicU64 = AtomicU64::new(0);

#[test]
fn no_std_libraries_compile_and_link_from_separate_rust_consumers() {
    for (source, assertions, allocated) in [
        (
            "pub let magnitude (value : I32) : I32 = abs value",
            "assert_eq!(arem_sample::magnitude(-42), 42);",
            false,
        ),
        (
            "pub let text (_ : Unit) : String = \"portable\"\npub let identity (value : String) : String = value",
            "assert_eq!(arem_sample::identity(arem_sample::text(())), \"portable\");",
            true,
        ),
        (
            "unopen Core.Prelude\nlet dead (_ : Unit) : String = \"unused\"\npub let identity (value : I32) : I32 = value",
            "assert_eq!(arem_sample::identity(42), 42);",
            false,
        ),
        (
            "pub let identity (value : String) : String = value",
            "assert_eq!(arem_sample::identity(String::from(\"owned\")), \"owned\");",
            true,
        ),
    ] {
        let mut fixture = Fixture::new(&[("Main.arem", source)]);
        let checked = check_file(&fixture.root.join("Main.arem"), None).unwrap();
        let rust = aremc::codegen::emit_rust_no_std(&checked).unwrap();
        assert!(rust.contains("#![no_std]"));
        assert_eq!(rust.contains("extern crate alloc;"), allocated, "{rust}");
        assert!(!rust.contains("std::"));
        fixture.write("generated.rs", &rust);
        fixture.rustc(
            "generated.rs",
            &["--crate-type=rlib", "--crate-name=arem_sample"],
            "libarem_sample.rlib",
        );
        fixture.write("consumer.rs", &format!("fn main() {{ {assertions} }}"));
        fixture.rustc(
            "consumer.rs",
            &["--extern", "arem_sample=libarem_sample.rlib"],
            "consumer",
        );
        succeeds(
            Command::new(fixture.root.join("consumer"))
                .output()
                .unwrap(),
        );
    }
}

#[test]
fn entry_reexports_do_not_join_the_rust_library_api() {
    let mut fixture = Fixture::new(&[
        (
            "Main.arem",
            "open public Library (value)\npub let identity (n : I32) : I32 = n",
        ),
        ("Library.arem", "pub let value = 41"),
    ]);
    fixture.write("generated.rs", &fixture.emit().unwrap());
    fixture.rustc(
        "generated.rs",
        &["--crate-type=rlib", "--crate-name=arem_sample"],
        "libarem_sample.rlib",
    );
    // The entry's own public bindings still form the Rust API.
    fixture.write(
        "consumer.rs",
        "fn main() { assert_eq!(arem_sample::identity(40), 40); }",
    );
    fixture.rustc(
        "consumer.rs",
        &["--extern", "arem_sample=libarem_sample.rlib"],
        "consumer",
    );
    succeeds(
        Command::new(fixture.root.join("consumer"))
            .output()
            .unwrap(),
    );
    // The re-exported name is reachable from Arem, but never becomes a Rust
    // export: Arem-level re-exports do not widen the entry's native surface.
    fixture.write("leaked.rs", "fn main() { let _ = arem_sample::value; }");
    let result = Command::new("rustc")
        .current_dir(&fixture.root)
        .args([
            "--edition=2024",
            "-Dwarnings",
            "leaked.rs",
            "--extern",
            "arem_sample=libarem_sample.rlib",
            "-o",
            "leaked",
        ])
        .output()
        .unwrap();
    assert!(
        !result.status.success(),
        "entry re-exports must not surface in the Rust API:\n{}",
        String::from_utf8_lossy(&result.stderr)
    );
}

#[test]
fn portable_result_is_the_native_rust_type() {
    let mut fixture = Fixture::new(&[(
        "Main.arem",
        "open Core.Result\npub let recover value = match value with | Ok n -> n | Err _ -> 42\npub let success (n : I32) : Result<I32, Bool> = Ok n",
    )]);
    let checked = check_file(&fixture.root.join("Main.arem"), None).unwrap();
    let rust = aremc::codegen::emit_rust_no_std(&checked).unwrap();
    assert!(!rust.contains("extern crate alloc"));
    fixture.write("generated.rs", &rust);
    fixture.rustc(
        "generated.rs",
        &["--crate-type=rlib", "--crate-name=portable"],
        "libportable.rlib",
    );
    fixture.write("consumer.rs", "fn main() { assert_eq!(portable::recover(Err(false)), 42); assert_eq!(portable::success(7), Ok(7)); }");
    fixture.rustc(
        "consumer.rs",
        &["--extern", "portable=libportable.rlib"],
        "consumer",
    );
    succeeds(
        Command::new(fixture.root.join("consumer"))
            .output()
            .unwrap(),
    );
}

#[test]
fn portable_io_uses_inline_thunks_and_keeps_result_errors_as_values() {
    let mut fixture = Fixture::new(&[("Main.arem", "")]);
    let checked = aremc::project::check_bundled(&["Core".into(), "IO".into()]).unwrap();
    let rust = aremc::codegen::emit_rust_no_std(&checked).unwrap();
    assert!(rust.contains("#![no_std]"));
    assert!(!rust.contains("alloc::") && !rust.contains("extern crate alloc"));
    fixture.write("portable.rs", &rust);
    fixture.rustc(
        "portable.rs",
        &["--crate-type=rlib", "--crate-name=portable", "-Dwarnings"],
        "libportable.rlib",
    );
    fixture.write(
        "consumer.rs",
        r#"
use core::cell::Cell;
use portable::{bind, defer, pure, unsafe_perform_io};

fn main() {
    struct Owned(i32);
    let owned = Owned(21);
    let calls = Cell::new(0);
    let counter = &calls;
    let action = defer(move |()| {
        counter.set(counter.get() + 1);
        Err::<(), _>(owned)
    });
    let action = bind(action, |result| {
        counter.set(counter.get() + 1);
        pure(result.err().unwrap())
    });
    assert_eq!(calls.get(), 0);
    assert_eq!(unsafe_perform_io(action).0, 21);
    assert_eq!(calls.get(), 2);
}
"#,
    );
    fixture.rustc(
        "consumer.rs",
        &["--extern", "portable=libportable.rlib"],
        "consumer",
    );
    succeeds(
        Command::new(fixture.root.join("consumer"))
            .output()
            .unwrap(),
    );
}

#[test]
fn inline_and_runtime_selected_library_actions_are_deferred_and_return_native_results() {
    let mut fixture = Fixture::new(&[(
        "Main.arem",
        r#"
open Core.IO
open Core.Result
foreign checked_add : I32 -> I32 -> IO<Result<I32, Bool>> = rust "probe::checked_add"

pub let make (observe : I32 -> I32) (value : I32) =
  checked_add (observe value) (observe 1)

pub let forward (value : I32) = checked_add value 1

pub let recovered (value : I32) =
  let* result = forward value in
  defer (fun once (_ : Unit) -> match result with | Ok n -> n | Err _ -> 42)

pub let choose (condition : Unit -> Bool) (observe : I32 -> I32) (value : I32) =
  if condition () then checked_add (observe value) 1 else checked_add (observe 0) value

pub let choose_arm tag (observe : I32 -> I32) =
  match tag with
  | 0i32 when observe 10 = 10 -> forward (observe 20)
  | 1i32 -> checked_add (observe 30) 12
  | _ -> pure (Err (observe 40 = 40))
"#,
    )]);
    let checked = check_file(&fixture.root.join("Main.arem"), None).unwrap();
    let rust = aremc::codegen::emit_rust_no_std(&checked).unwrap();
    assert!(rust.contains("IO<impl ::core::ops::FnOnce(()) -> ::core::result::Result<i32, bool>>"));
    assert!(!rust.contains("extern crate alloc"));
    assert!(!rust.contains("Box<"));
    fixture.write("generated.rs", &rust);
    fixture.write(
        "probe.rs",
        r#"
#![no_std]
use core::sync::atomic::{AtomicUsize, Ordering};

pub static CALLS: AtomicUsize = AtomicUsize::new(0);

pub fn checked_add(left: i32, right: i32) -> Result<i32, bool> {
    CALLS.fetch_add(1, Ordering::Relaxed);
    left.checked_add(right).ok_or(true)
}
"#,
    );
    fixture.rustc("probe.rs", &["--crate-type=rlib"], "libprobe.rlib");
    fixture.rustc(
        "generated.rs",
        &[
            "--crate-type=rlib",
            "--crate-name=actions",
            "--extern",
            "probe=libprobe.rlib",
        ],
        "libactions.rlib",
    );
    fixture.write(
        "consumer.rs",
        r#"
use actions::__arem_io::unsafe_perform_io;
use std::{cell::RefCell, sync::atomic::Ordering};

fn main() {
    let events = RefCell::new(Vec::new());
    let action = actions::make(|value| { events.borrow_mut().push(value); value }, 41);
    assert_eq!(*events.borrow(), [41, 1]);
    assert_eq!(probe::CALLS.load(Ordering::Relaxed), 0);
    let result: Result<i32, bool> = unsafe_perform_io(action);
    assert_eq!(result, Ok(42));
    assert_eq!(probe::CALLS.load(Ordering::Relaxed), 1);

    let action = actions::forward(i32::MAX);
    assert_eq!(probe::CALLS.load(Ordering::Relaxed), 1);
    assert_eq!(unsafe_perform_io(action), Err(true));
    let action = actions::recovered(i32::MAX);
    assert_eq!(probe::CALLS.load(Ordering::Relaxed), 2);
    assert_eq!(unsafe_perform_io(action), 42);
    assert_eq!(probe::CALLS.load(Ordering::Relaxed), 3);

    let abandoned = actions::forward(0);
    drop(abandoned);
    assert_eq!(probe::CALLS.load(Ordering::Relaxed), 3);

    let observe = |value| { events.borrow_mut().push(value); value };
    events.borrow_mut().clear();
    let action = actions::choose(|()| { observe(-1); true }, observe, i32::MAX);
    assert_eq!(*events.borrow(), [-1, i32::MAX]);
    assert_eq!(probe::CALLS.load(Ordering::Relaxed), 3);
    let result: Result<i32, bool> = unsafe_perform_io(action);
    assert_eq!(result, Err(true));
    assert_eq!(probe::CALLS.load(Ordering::Relaxed), 4);
    events.borrow_mut().clear();
    let action = actions::choose(|()| { observe(-1); false }, observe, 42);
    assert_eq!(*events.borrow(), [-1, 0]);
    assert_eq!(probe::CALLS.load(Ordering::Relaxed), 4);
    assert_eq!(unsafe_perform_io(action), Ok(42));

    for (tag, expected_events, expected_result, calls) in [
        (0, &[10, 20][..], Ok(21), 6),
        (1, &[30][..], Ok(42), 7),
        (2, &[40][..], Err(true), 7),
    ] {
        events.borrow_mut().clear();
        let before = probe::CALLS.load(Ordering::Relaxed);
        let action = actions::choose_arm(tag, observe);
        assert_eq!(*events.borrow(), expected_events);
        assert_eq!(probe::CALLS.load(Ordering::Relaxed), before);
        assert_eq!(unsafe_perform_io(action), expected_result);
        assert_eq!(probe::CALLS.load(Ordering::Relaxed), calls);
    }
    drop(actions::choose_arm(1, observe));
    assert_eq!(probe::CALLS.load(Ordering::Relaxed), 7);
}
"#,
    );
    let linkage = [
        "--extern",
        "actions=libactions.rlib",
        "--extern",
        "probe=libprobe.rlib",
        "-L",
        "dependency=.",
    ];
    fixture.rustc("consumer.rs", &linkage, "consumer");
    succeeds(
        Command::new(fixture.root.join("consumer"))
            .output()
            .unwrap(),
    );

    fixture.write("consumer.rs", "fn main() { let action = actions::forward(41); let _ = actions::__arem_io::unsafe_perform_io(action); let _ = actions::__arem_io::unsafe_perform_io(action); }");
    let failure = Command::new("rustc")
        .current_dir(&fixture.root)
        .args(["--edition=2024", "consumer.rs", "--emit=metadata", "-o"])
        .arg(fixture.root.join("invalid.rmeta"))
        .args(linkage)
        .output()
        .unwrap();
    fixture.files.insert(fixture.root.join("invalid.rmeta"));
    assert!(!failure.status.success());
    assert!(String::from_utf8_lossy(&failure.stderr).contains("moved value"));
}

#[test]
fn owned_io_parameters_can_be_forwarded_composed_and_consumed_by_rust() {
    let mut fixture = Fixture::new(&[(
        "Main.arem",
        r#"
open Core.IO
open Core.Result

pub let pass (action : IO<'a>) = action
pub let execute (action : IO<Result<I32, Bool>>) = unsafe_perform_io (pass action)

pub let sequence (first : IO<Unit>) (second : IO<'a>) =
  let* _ = first in pass second

pub let local value = execute (pure (Ok value))
"#,
    )]);
    let checked = check_file(&fixture.root.join("Main.arem"), None).unwrap();
    let generated = aremc::codegen::emit_rust_no_std(&checked).unwrap();
    assert!(!generated.contains("extern crate alloc"));
    assert!(!generated.contains("Box<"));
    fixture.write("generated.rs", &generated);
    fixture.rustc(
        "generated.rs",
        &["--crate-type=rlib", "--crate-name=actions"],
        "libactions.rlib",
    );
    fixture.write(
        "consumer.rs",
        r#"
use actions::__arem_io::{defer, unsafe_perform_io};
use std::cell::RefCell;

fn main() {
    let events = RefCell::new(Vec::new());
    let first = defer(|()| events.borrow_mut().push(1));
    let second = defer(|()| {
        events.borrow_mut().push(2);
        Err(true)
    });
    let action = actions::pass(actions::sequence(first, second));
    assert!(events.borrow().is_empty());
    let result: Result<i32, bool> = actions::execute(action);
    assert_eq!(result, Err(true));
    assert_eq!(*events.borrow(), [1, 2]);

    let owned = String::from("owned");
    let action = actions::pass(defer(move |()| owned));
    assert_eq!(unsafe_perform_io(action), "owned");
    assert_eq!(actions::local(42), Ok(42));
    drop(actions::pass(defer(|()| {
        events.borrow_mut().push(3);
    })));
    assert_eq!(*events.borrow(), [1, 2]);
}
"#,
    );
    let linkage = ["--extern", "actions=libactions.rlib"];
    fixture.rustc("consumer.rs", &linkage, "consumer");
    succeeds(
        Command::new(fixture.root.join("consumer"))
            .output()
            .unwrap(),
    );

    fixture.write(
        "consumer.rs",
        "fn main() { let action = actions::__arem_io::pure(Ok(42)); let _ = actions::execute(action); let _ = actions::execute(action); }",
    );
    let failure = Command::new("rustc")
        .current_dir(&fixture.root)
        .args(["--edition=2024", "consumer.rs", "--emit=metadata", "-o"])
        .arg(fixture.root.join("invalid.rmeta"))
        .args(linkage)
        .output()
        .unwrap();
    fixture.files.insert(fixture.root.join("invalid.rmeta"));
    assert!(!failure.status.success());
    assert!(String::from_utf8_lossy(&failure.stderr).contains("moved value"));
}

#[test]
fn library_io_helpers_can_capture_owned_values_and_borrows() {
    let mut fixture = Fixture::new(&[(
        "Main.arem",
        r#"
open Core.IO
pub let capture value = pure value
pub let get (value : &I32) = defer (fun once (_ : Unit) -> *value)
pub let sequence value =
  bind (pure value) (fun once next -> pure (next + 1))
pub let run value = unsafe_perform_io (sequence value)
"#,
    )]);
    succeeds(fixture.run(
        r#"
use generated::__arem_io::unsafe_perform_io;
let owned = generated::capture(String::from("owned"));
assert_eq!(unsafe_perform_io(owned), "owned");
let value = 42;
assert_eq!(unsafe_perform_io(generated::get(&value)), 42);
assert_eq!(generated::run(41), 42);
"#,
        true,
    ));
}

#[test]
fn runtime_selected_io_actions_preserve_borrowed_captures_through_bind() {
    let mut fixture = Fixture::new(&[(
        "Main.arem",
        r#"
open Core.IO
pub let choose flag (left : &I32) (right : &I32) =
  let* value =
    if flag then defer (fun once (_ : Unit) -> *left)
    else defer (fun once (_ : Unit) -> *right)
  in pure (value + 1)
"#,
    )]);
    succeeds(fixture.run(
        r#"
use generated::__arem_io::unsafe_perform_io;
let left = 20;
let right = 41;
assert_eq!(unsafe_perform_io(generated::choose(true, &left, &right)), 21);
assert_eq!(unsafe_perform_io(generated::choose(false, &left, &right)), 42);
"#,
        true,
    ));
}

#[test]
fn hosted_library_actions_use_std_io_without_running_at_construction() {
    let mut fixture = Fixture::new(&[(
        "Main.arem",
        "open Std.IO\npub let line message = Std.IO.print_line message",
    )]);
    let output = fixture.run(
        r#"
let action = generated::line(String::from("deferred"));
println!("constructed");
let output: Result<(), std::io::Error> = generated::__arem_io::unsafe_perform_io(action);
assert!(output.is_ok());
"#,
        true,
    );
    assert_eq!(output.stdout, b"constructed\ndeferred\n");
    succeeds(output);
}

#[test]
fn initialized_instance_methods_return_deferred_fallible_actions() {
    let mut fixture = Fixture::new(&[(
        "Main.arem",
        r#"
open Core.IO
open Core.Result
open Std.IO

type Settings = { value: I32 }
let settings =
  let written = unsafe_perform_io (Std.IO.print_line "initialized") in
  { value = 42i32 }

pub let report fail =
  let* written = Std.IO.print_line "executed" in
  pure (match written with
        | Err _ -> Err false
        | Ok _ -> if fail then Err true else Ok settings.value)
"#,
    )]);
    let output = fixture.run(
        r#"
use generated::__arem_initialization::initialize;
use generated::__arem_io::unsafe_perform_io;

println!("before initialization");
let instance = initialize();
drop(instance.report(false));
let success = instance.report(false);
let failure = instance.report(true);
println!("actions built");
let result: Result<i32, bool> = unsafe_perform_io(success);
assert_eq!(result, Ok(42));
assert_eq!(unsafe_perform_io(failure), Err(true));
println!("finished");
"#,
        true,
    );
    assert_eq!(
        output.stdout,
        b"before initialization\ninitialized\nactions built\nexecuted\nexecuted\nfinished\n"
    );
    succeeds(output);
}

const PROBE_LINKAGE: &[&str] = &[
    "--extern",
    "library=liblibrary.rlib",
    "--extern",
    "probe=libprobe.rlib",
    "-L",
    "dependency=.",
];

#[test]
fn nested_io_signatures_defer_each_stage_for_rust_consumers() {
    let mut fixture = Fixture::new(&[(
        "Main.arem",
        r#"
open Core.IO
open Core.Result
open Std.IO

pub let request (reject : Bool) : IO<IO<Result<I32, Bool>>> =
  let* _ = Std.IO.print_line "outer" in
  pure (let* _ = Std.IO.print_line "inner" in
        pure (if reject then Err true else Ok 42i32))

pub let wrap (action : IO<Result<I32, Bool>>) : IO<IO<IO<Result<I32, Bool>>>> =
  pure (pure action)

pub let flatten (action : IO<IO<Result<I32, Bool>>>) : IO<Result<I32, Bool>> =
  let* inner = action in inner
"#,
    )]);
    let output = fixture.run(
        r#"
use generated::__arem_io::{defer, unsafe_perform_io as run};
use std::cell::Cell;

drop(generated::request(false));
let success = generated::request(false);
let failure = generated::request(true);
println!("constructed");
let inner = run(success);
println!("outer ran");
let success: Result<i32, bool> = run(inner);
assert_eq!(success, Ok(42));
let failure: Result<i32, bool> = run(generated::flatten(failure));
assert_eq!(failure, Err(true));

let calls = Cell::new(0);
let borrowed = defer(|()| { calls.set(calls.get() + 1); Ok(7) });
let nested = generated::wrap(borrowed);
let nested = run(nested);
assert_eq!(calls.get(), 0);
let action = generated::flatten(nested);
assert_eq!(calls.get(), 0);
assert_eq!(run(action), Ok(7));
assert_eq!(calls.get(), 1);
"#,
        true,
    );
    assert_eq!(
        output.stdout,
        b"constructed\nouter\nouter ran\ninner\nouter\ninner\n"
    );
    succeeds(output);
}

#[test]
fn direct_foreign_exports_defer_calls_and_preserve_native_results() {
    let mut fixture = Fixture::new(&[(
        "Main.arem",
        r#"
open Core.IO
open Core.Result (Result)

pub foreign type Failure = rust "probe::Failure"
pub foreign request : U32 -> Bool -> IO<Result<U32, Failure>> = rust "probe::request"
pub foreign tick : Unit -> IO<U32> = rust "probe::tick"
pub foreign keep : 'a -> IO<'a> = rust "core::convert::identity"
pub let staged (code : U32) (reject : Bool) : IO<IO<Result<U32, Failure>>> =
  let* _ = tick () in pure (request code reject)
"#,
    )]);
    let checked = check_file(&fixture.root.join("Main.arem"), None).unwrap();
    let generated = aremc::codegen::emit_rust_no_std(&checked).unwrap();
    assert!(!generated.contains("extern crate alloc"));
    fixture.write("generated.rs", &generated);
    fixture.write(
        "probe.rs",
        r#"
#![no_std]
use core::sync::atomic::{AtomicU32, Ordering::Relaxed};

pub static CALLS: AtomicU32 = AtomicU32::new(0);

#[derive(Debug, PartialEq, Eq)]
pub struct Failure(pub u32);

pub fn request(code: u32, reject: bool) -> Result<u32, Failure> {
    CALLS.fetch_add(1, Relaxed);
    if reject { Err(Failure(code)) } else { Ok(code) }
}

pub fn tick() -> u32 {
    CALLS.fetch_add(1, Relaxed) + 1
}
"#,
    );
    fixture.rustc("probe.rs", &["--crate-type=rlib"], "libprobe.rlib");
    fixture.rustc(
        "generated.rs",
        &[
            "--crate-type=rlib",
            "--crate-name=library",
            "--extern",
            "probe=libprobe.rlib",
        ],
        "liblibrary.rlib",
    );
    fixture.write(
        "consumer.rs",
        r#"
use library::__arem_io::unsafe_perform_io;
use std::sync::atomic::Ordering::Relaxed;

struct Owned(String);

fn main() {
    assert_eq!(probe::CALLS.load(Relaxed), 0);
    drop(library::request(0, false));
    let success = library::request(41, false);
    let failure = library::request(42, true);
    let tick = library::tick(());
    let owned = library::keep(Owned(String::from("owned")));
    assert_eq!(probe::CALLS.load(Relaxed), 0);

    let result: Result<u32, probe::Failure> = unsafe_perform_io(success);
    assert_eq!(result, Ok(41));
    assert_eq!(probe::CALLS.load(Relaxed), 1);
    assert_eq!(unsafe_perform_io(failure), Err(probe::Failure(42)));
    assert_eq!(probe::CALLS.load(Relaxed), 2);
    assert_eq!(unsafe_perform_io(tick), 3);
    assert_eq!(unsafe_perform_io(owned).0, "owned");
    assert_eq!(probe::CALLS.load(Relaxed), 3);

    let outer = library::staged(43, true);
    assert_eq!(probe::CALLS.load(Relaxed), 3);
    let inner = unsafe_perform_io(outer);
    assert_eq!(probe::CALLS.load(Relaxed), 4);
    assert_eq!(unsafe_perform_io(inner), Err(probe::Failure(43)));
    assert_eq!(probe::CALLS.load(Relaxed), 5);
}
"#,
    );
    fixture.rustc("consumer.rs", PROBE_LINKAGE, "consumer");
    succeeds(
        Command::new(fixture.root.join("consumer"))
            .output()
            .unwrap(),
    );
}

fn portable_instance_io_fixture() -> Fixture {
    let mut fixture = Fixture::new(&[(
        "Main.arem",
        r#"
open Core.IO
open Core.Result
foreign next_code : Unit -> IO<I32> = rust "probe::next_code"
foreign send : I32 -> Bool -> IO<Result<I32, I32>> = rust "probe::send"

type Settings = { code: I32 }
let settings = { code = unsafe_perform_io (next_code ()) }

pub let request reject =
  defer (fun once (_ : Unit) -> unsafe_perform_io (send settings.code reject))
"#,
    )]);
    let checked = check_file(&fixture.root.join("Main.arem"), None).unwrap();
    let generated = aremc::codegen::emit_rust_no_std(&checked).unwrap();
    assert!(generated.contains("#![no_std]"));
    assert!(!generated.contains("extern crate alloc"));
    fixture.write("generated.rs", &generated);
    fixture.write(
        "probe.rs",
        r#"
#![no_std]
use core::sync::atomic::{AtomicI32, Ordering::Relaxed};

pub static INITIALIZATIONS: AtomicI32 = AtomicI32::new(0);
pub static REQUESTS: AtomicI32 = AtomicI32::new(0);

pub fn next_code() -> i32 {
    41 + INITIALIZATIONS.fetch_add(1, Relaxed)
}

pub fn send(code: i32, reject: bool) -> Result<i32, i32> {
    REQUESTS.fetch_add(1, Relaxed);
    if reject { Err(code) } else { Ok(code) }
}
"#,
    );
    fixture.rustc("probe.rs", &["--crate-type=rlib"], "libprobe.rlib");
    fixture.rustc(
        "generated.rs",
        &[
            "--crate-type=rlib",
            "--crate-name=library",
            "--extern",
            "probe=libprobe.rlib",
        ],
        "liblibrary.rlib",
    );
    fixture
}

#[test]
fn portable_instance_methods_return_deferred_foreign_results() {
    let mut fixture = portable_instance_io_fixture();
    fixture.write(
        "consumer.rs",
        r#"
use library::{__arem_initialization::initialize, __arem_io::unsafe_perform_io};
use std::sync::atomic::Ordering::Relaxed;

fn main() {
    assert_eq!(probe::INITIALIZATIONS.load(Relaxed), 0);
    assert_eq!(probe::REQUESTS.load(Relaxed), 0);

    let first = initialize();
    let second = initialize();
    assert_eq!(probe::INITIALIZATIONS.load(Relaxed), 2);
    drop(first.request(false));
    let success = first.request(false);
    let failure = second.request(true);
    assert_eq!(probe::REQUESTS.load(Relaxed), 0);

    let result: Result<i32, i32> = unsafe_perform_io(success);
    assert_eq!(result, Ok(41));
    drop(first);
    assert_eq!(probe::REQUESTS.load(Relaxed), 1);
    assert_eq!(unsafe_perform_io(failure), Err(42));
    assert_eq!(probe::REQUESTS.load(Relaxed), 2);
    assert_eq!(probe::INITIALIZATIONS.load(Relaxed), 2);
}
"#,
    );
    fixture.rustc("consumer.rs", PROBE_LINKAGE, "consumer");
    succeeds(
        Command::new(fixture.root.join("consumer"))
            .output()
            .unwrap(),
    );
}

#[test]
fn deferred_instance_actions_cannot_outlive_their_initialized_state() {
    let mut fixture = portable_instance_io_fixture();
    fixture.write(
        "consumer.rs",
        r#"
use library::{__arem_initialization::initialize, __arem_io::unsafe_perform_io};

fn main() {
    let instance = initialize();
    let action = instance.request(false);
    drop(instance);
    let _ = unsafe_perform_io(action);
}
"#,
    );
    let metadata = fixture.root.join("invalid.rmeta");
    fixture.files.insert(metadata.clone());
    let output = Command::new("rustc")
        .current_dir(&fixture.root)
        .args(["--edition=2024", "consumer.rs", "--emit=metadata", "-o"])
        .arg(metadata)
        .args(PROBE_LINKAGE)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{stderr}");
    assert!(
        stderr.contains("error[E0505]")
            && stderr.contains("cannot move out of `instance` because it is borrowed")
            && stderr.contains("drop(instance);"),
        "{stderr}"
    );
}

#[test]
fn bundled_core_library_surfaces_do_not_reference_alloc() {
    let mut fixture = Fixture::new(&[("Main.arem", "")]);
    for module in [
        "Cmp",
        "Cmp.Ord",
        "Cmp.PartialOrd",
        "Cmp.PartialEq",
        "Clone",
        "Prelude",
        "IO",
        "Result",
        "Function",
        "Option",
        "Num",
        "Num.Convert",
        "Ops",
        "Bool",
    ] {
        let name = format!("Core.{module}")
            .split('.')
            .map(str::to_owned)
            .collect::<Vec<_>>();
        let checked = aremc::project::check_bundled(&name).unwrap();
        let rust = aremc::codegen::emit_rust_no_std(&checked).unwrap();
        assert!(
            !rust.contains("alloc::") && !rust.contains("extern crate alloc"),
            "{module}"
        );
        fixture.write("core_module.rs", &rust);
        fixture.rustc(
            "core_module.rs",
            &["--crate-type=rlib", "-Dwarnings"],
            "libcore_module.rlib",
        );
    }
}

#[test]
fn no_std_rejects_loaded_hosted_modules_and_explicit_std_mappings_even_if_unused() {
    for source in [
        "open Std\npub let identity (value : I32) : I32 = value",
        "open Std.IO\npub let identity (value : I32) : I32 = value",
        "foreign type Error = rust \"std::io::Error\"\npub let identity (value : I32) : I32 = value",
        "open Core.IO\nforeign output : String -> IO<Unit> = rust \"std::mem::drop\"\npub let identity (value : I32) : I32 = value",
    ] {
        let fixture = Fixture::new(&[("Main.arem", source)]);
        let checked = check_file(&fixture.root.join("Main.arem"), None).unwrap();
        let error = aremc::codegen::emit_rust_no_std(&checked).unwrap_err();
        assert!(error.diagnostic.message.contains("--no-std"), "{error}");
    }
}

#[test]
fn default_prelude_io_dependencies_do_not_force_io_into_pure_rust_libraries() {
    let mut fixture = Fixture::new(&[(
        "Main.arem",
        "pub let answer (value : I32) : I32 = value + 1",
    )]);
    let checked = check_file(&fixture.root.join("Main.arem"), None).unwrap();
    assert!(
        checked
            .project
            .modules
            .contains_key(&PathBuf::from("Core/IO.arem"))
    );
    let rust = fixture.emit().unwrap();
    assert_eq!(rust.matches("mod __arem_module_").count(), 1);
    assert!(!rust.contains("__AremType"));
    assert!(!rust.contains("__arem::Outcome"));
    succeeds(fixture.run("assert_eq!(generated::answer(41), 42);", true));
}

#[test]
fn pure_functions_in_mixed_dependencies_do_not_need_unused_declarations() {
    let mut fixture = Fixture::new(&[
        (
            "Main.arem",
            "open Shared\npub let answer (value : I32) : I32 = Shared.after value",
        ),
        (
            "Shared.arem",
            "open Core.IO\nopen Core.Result\npub type Box<'a> = Box of 'a\npub trait Marker {}\nimpl Marker for I32 {}\npub let before (value : I32) : I32 = value + 1\npub foreign read : String -> IO<Result<String, IoError>> = rust \"std::fs::read_to_string\"\npub let after (value : I32) : I32 = before value + 1",
        ),
    ]);
    succeeds(fixture.run("assert_eq!(generated::answer(40), 42);", true));
}

#[test]
fn unused_mixed_dependencies_cannot_hide_strict_top_level_initializers() {
    for initializer in [
        "let strict = let ignored = unsafe_perform_io (print_line_or_panic \"do not discard\") in (1, pure ())",
        "let action = print_line_or_panic \"deferred but still initialized\"",
        "let value = ({ value = 42i32 }, fun (value : I32) -> value)",
    ] {
        let source = format!("open Core.IO\npub type Record = {{ value: I32 }}\n{initializer}");
        let fixture = Fixture::new(&[
            (
                "Main.arem",
                "open Shared\npub let answer (value : I32) : I32 = value + 1",
            ),
            ("Shared.arem", &source),
        ]);
        let error = fixture.emit().unwrap_err();
        assert!(error.path.ends_with("Shared.arem"));
        assert!(
            error.diagnostic.message.contains("top-level values"),
            "{error}"
        );
        assert!(
            error.source.as_ref().unwrap()[error.diagnostic.span.start..].starts_with(initializer)
        );
    }
}

#[test]
fn unused_foreign_implementation_evidence_is_never_silently_discarded() {
    for target in ["Error", "I32"] {
        let source = format!(
            "unopen Core.Prelude\npub pure foreign trait Clone = rust \"core::clone::Clone\" {{ let clone : &Self -> Self }}\nforeign type Error = rust \"std::io::Error\"\nforeign impl Clone for {target} {{}}"
        );
        let mut fixture = Fixture::new(&[
            (
                "Main.arem",
                "open Shared\npub let answer (value : I32) : I32 = value + 1",
            ),
            ("Shared.arem", &source),
        ]);
        let rust = fixture.emit().unwrap();
        fixture.write("generated.rs", &rust);
        fixture.files.insert(fixture.root.join("libevidence.rlib"));
        let output = Command::new("rustc")
            .current_dir(&fixture.root)
            .args([
                "--edition=2024",
                "--crate-type=rlib",
                "generated.rs",
                "-o",
                "libevidence.rlib",
            ])
            .output()
            .unwrap();
        assert_eq!(
            output.status.success(),
            target == "I32",
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn reachable_unsupported_foreign_values_cannot_resolve_to_shadowed_old_functions() {
    let fixture = Fixture::new(&[
        (
            "Main.arem",
            "open Shared\npub let answer (value : I32) : I32 = let ignored = Shared.operation value in value",
        ),
        (
            "Shared.arem",
            "open Core.IO\npub let operation (value : I32) : I32 = value + 100\npub foreign operation : I32 -> I32 -> IO<I32> = rust \"core::cmp::max\"",
        ),
    ]);
    let error = fixture.emit().unwrap_err();
    assert!(error.path.ends_with("Shared.arem"));
    assert!(
        error
            .diagnostic
            .message
            .contains("requires --emit-rust-bin")
    );
    assert!(
        error.source.as_ref().unwrap()[error.diagnostic.span.start..]
            .starts_with("pub foreign operation")
    );
}

#[test]
fn constructors_cannot_resolve_to_shadowed_old_functions() {
    let mut fixture = Fixture::new(&[
        (
            "Main.arem",
            "open Shared\npub let answer (value : I32) : I32 = let ignored = Shared.Build value in value",
        ),
        (
            "Shared.arem",
            "pub let Build (value : I32) : I32 = value + 100\npub type Box = Build of I32",
        ),
    ]);
    succeeds(fixture.run("assert_eq!(generated::answer(42), 42);", true));
    assert!(!fixture.emit().unwrap().contains("100i32"));
}

#[test]
fn earlier_function_captures_survive_later_foreign_or_constructor_shadowing() {
    for source in [
        "open Core.IO\npub let operation (value : I32) : I32 = value + 1\npub let before (value : I32) : I32 = operation value\npub foreign operation : I32 -> IO<I32> = rust \"std::convert::identity\"",
        "pub let operation (value : I32) : I32 = value + 1\npub let before (value : I32) : I32 = operation value\npub type Box = operation of I32",
    ] {
        let mut fixture = Fixture::new(&[
            (
                "Main.arem",
                "open Shared\npub let answer (value : I32) : I32 = Shared.before value",
            ),
            ("Shared.arem", source),
        ]);
        succeeds(fixture.run("assert_eq!(generated::answer(41), 42);", true));
    }
}

#[test]
fn reachable_trait_calls_in_dependencies_use_checked_implementations() {
    let mut fixture = Fixture::new(&[
        (
            "Main.arem",
            "open Shared\npub let answer (value : I32) : I32 = Shared.call value",
        ),
        (
            "Shared.arem",
            "pub trait Step { let step : Self -> Self }\nimpl Step for I32 { let step value = value + 1 }\npub let call (value : I32) : I32 = Step.step value",
        ),
    ]);
    succeeds(fixture.run("assert_eq!(generated::answer(41), 42);", true));
}

#[test]
fn reachable_dependency_record_construction_is_lowered_in_libraries() {
    let mut fixture = Fixture::new(&[
        (
            "Main.arem",
            "open Shared\npub let answer (value : I32) : I32 = Shared.call value",
        ),
        (
            "Shared.arem",
            "pub type Record = { value: I32 }\npub let call (value : I32) : I32 = let ignored = { value = value } in value",
        ),
    ]);
    succeeds(fixture.run("assert_eq!(generated::answer(42), 42);", true));
    succeeds(fixture.run("assert_eq!(generated::answer(42), 42);", false));
}

#[test]
fn selective_opens_and_unopens_preserve_native_library_resolution() {
    let mut fixture = Fixture::new(&[
        (
            "Main.arem",
            "unopen Core.Prelude (abs)\nopen A (step)\nlet earlier x = step x\nunopen A (step)\nopen B (step)\nunopen A\npub let answer x = earlier x + step x + A.step x + Core.Prelude.abs x\nlet step x = x + 100\nunopen B (step)\npub let local x = step x",
        ),
        (
            "A.arem",
            "pub let step x = x + 1\npub let unused x = x + 1000",
        ),
        ("B.arem", "pub let step x = x + 10"),
    ]);
    succeeds(fixture.run(
        "assert_eq!(generated::answer(2), 20); assert_eq!(generated::local(2), 102);",
        true,
    ));
}

struct Fixture {
    root: PathBuf,
    files: BTreeSet<PathBuf>,
    directories: BTreeSet<PathBuf>,
}

impl Fixture {
    fn new(files: &[(&str, &str)]) -> Self {
        let parent =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/aremc-codegen-tests");
        fs::create_dir_all(&parent).unwrap();
        let root = parent.join(format!(
            "{}-{}",
            std::process::id(),
            NEXT_DIRECTORY.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let mut fixture = Self {
            root,
            files: BTreeSet::new(),
            directories: BTreeSet::new(),
        };
        for (name, source) in files {
            fixture.write(name, source);
        }
        fixture
    }

    fn write(&mut self, name: &str, contents: &str) {
        let path = self.root.join(name);
        let mut parent = path.parent().unwrap();
        while parent != self.root {
            self.directories.insert(parent.into());
            parent = parent.parent().unwrap();
        }
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, support::hosted_source(contents).as_bytes()).unwrap();
        self.files.insert(path);
    }

    fn emit(&self) -> Result<String, ProjectError> {
        emit_rust(&check_file(&self.root.join("Main.arem"), None)?)
    }

    fn rustc(&mut self, source: &str, extra: &[&str], output: &str) {
        self.files.insert(self.root.join(output));
        let result = Command::new("rustc")
            .current_dir(&self.root)
            .args(["--edition=2024", "-Dwarnings", "-C", "overflow-checks=off"])
            .args(extra)
            .args([source, "-o", output])
            .output()
            .expect("rustc must be available for backend integration tests");
        assert!(
            result.status.success(),
            "generated Rust failed to compile:\n{}\n{}",
            String::from_utf8_lossy(&result.stderr),
            self.emit().unwrap()
        );
    }

    fn run(&mut self, assertions: &str, external_library: bool) -> Output {
        self.write("generated.rs", &self.emit().unwrap());
        let harness = if external_library {
            self.rustc(
                "generated.rs",
                &["--crate-type=rlib", "--crate-name=arem_sample"],
                "libarem_sample.rlib",
            );
            format!("use arem_sample as generated;\nfn main() {{ {assertions} }}\n")
        } else {
            format!(
                "mod generated {{ include!(\"generated.rs\"); }}\nfn main() {{ {assertions} }}\n"
            )
        };
        self.write("harness.rs", &harness);
        let extra = if external_library {
            vec!["--extern", "arem_sample=libarem_sample.rlib"]
        } else {
            vec![]
        };
        self.rustc("harness.rs", &extra, "program");
        Command::new(self.root.join("program")).output().unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        for path in &self.files {
            let _ = fs::remove_file(path);
        }
        let mut directories: Vec<_> = self.directories.iter().collect();
        directories.sort_by_key(|path| std::cmp::Reverse(path.components().count()));
        for path in directories {
            let _ = fs::remove_dir(path);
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
fn generated_native_library_can_be_called_from_a_separate_rust_crate() {
    let mut fixture = Fixture::new(&[("Main.arem", include_str!("../../../examples/Math.arem"))]);
    succeeds(fixture.run(
        "assert_eq!(generated::add(20, 22), 42); assert_eq!(generated::square(7), 49);",
        true,
    ));
}

#[test]
fn documented_rust_consumer_compiles_and_prints_the_expected_answer() {
    let mut fixture = Fixture::new(&[("Main.arem", include_str!("../../../examples/Math.arem"))]);
    fixture.write("generated.rs", &fixture.emit().unwrap());
    fixture.rustc(
        "generated.rs",
        &["--crate-type=rlib", "--crate-name=arem_math"],
        "libarem_math.rlib",
    );
    fixture.write(
        "consumer.rs",
        include_str!("../../../examples/rust_consumer.rs"),
    );
    fixture.rustc(
        "consumer.rs",
        &["--extern", "arem_math=libarem_math.rlib"],
        "program",
    );
    let output = Command::new(fixture.root.join("program")).output().unwrap();
    assert!(output.status.success());
    assert_eq!(output.stdout, b"42\n");
}

#[test]
fn recursion_conditionals_arithmetic_and_local_scopes_execute_correctly() {
    let mut fixture = Fixture::new(&[(
        "Main.arem",
        "pub let rec factorial n = if n = 0 then 1 else n * factorial (n - 1)\npub let adjust x = let x = x + 1 in let x = x * 2 in +x\npub let quotient x y = x / y\npub let neq x y = x <> y",
    )]);
    succeeds(fixture.run("assert_eq!(generated::factorial(6), 720); assert_eq!(generated::adjust(4), 10); assert_eq!(generated::quotient(9, 2), 4); assert!(generated::neq(1, 2));", false));
}

#[test]
fn strings_characters_unit_and_repeated_values_use_native_rust_types() {
    let mut fixture = Fixture::new(&[(
        "Main.arem",
        r#"
pub let choose flag (a : &String) (_ : Unit) = if flag then a else a
pub let reuse (text : &String) = choose false (choose true text ()) ()
pub let text (_ : Unit) = "quote: \"\nslash: \\ λ"
pub let character (_ : Unit) = 'λ'
pub let unit (_ : Unit) = ()
"#,
    )]);
    succeeds(fixture.run(r#"assert_eq!(generated::reuse(&String::from("hello")), "hello"); assert_eq!(generated::text(()), "quote: \"\nslash: \\ λ"); assert_eq!(generated::character(()), 'λ'); let _: () = generated::unit(());"#, false));
}

#[test]
fn source_imports_lower_to_rust_modules_and_fully_applied_native_calls() {
    let mut fixture = Fixture::new(&[
        (
            "Main.arem",
            "open Math.Arithmetic\npub let calculate (x : I32) = Math.Arithmetic.square (add x 1)",
        ),
        (
            "Math/Arithmetic.arem",
            "pub let add x y = x + y\npub let square (x : I32) = x * x",
        ),
    ]);
    succeeds(fixture.run("assert_eq!(generated::calculate(6), 49);", false));
}

#[test]
fn opened_names_shadow_without_changing_earlier_calls_or_qualified_names() {
    let mut fixture = Fixture::new(&[
        (
            "Main.arem",
            "open First\npub let before x = step x\nopen Second\npub let after x = step x\npub let qualified x = First.step x",
        ),
        ("First.arem", "pub let step x = x + 1"),
        ("Second.arem", "pub let step x = x + 2"),
    ]);
    succeeds(fixture.run("assert_eq!(generated::before(0), 1); assert_eq!(generated::after(0), 2); assert_eq!(generated::qualified(0), 1);", false));
}

#[test]
fn function_and_parameter_shadowing_preserves_lexical_resolution() {
    let mut fixture = Fixture::new(&[(
        "Main.arem",
        "pub let value x = x + 1\npub let prior x = value x\npub let value x = x + 2\npub let current x = value x\npub let local (value : I32) = value + 3\npub let apostrophe (x' : I32) = let y' = x' + 1 in y'",
    )]);
    succeeds(fixture.run("assert_eq!(generated::prior(0), 1); assert_eq!(generated::value(0), 2); assert_eq!(generated::current(0), 2); assert_eq!(generated::local(0), 3); assert_eq!(generated::apostrophe(0), 1);", false));
}

#[test]
fn rust_keywords_in_exported_names_are_raw_identifiers() {
    let mut fixture = Fixture::new(&[("Main.arem", "pub let loop x = x + 1")]);
    succeeds(fixture.run("assert_eq!(generated::r#loop(1), 2);", false));
}

#[test]
fn boolean_operators_short_circuit_and_conditionals_do_not_evaluate_other_branches() {
    let mut fixture = Fixture::new(&[(
        "Main.arem",
        "pub let and_safe x = false && (1 / x = 0)\npub let or_safe x = true || (1 / x = 0)\npub let branch x = if true then x else 1 / 0",
    )]);
    succeeds(fixture.run("assert!(!generated::and_safe(0)); assert!(generated::or_safe(0)); assert_eq!(generated::branch(5), 5);", false));
}

#[test]
fn integer_arithmetic_wraps_but_division_still_traps_with_overflow_checks_disabled() {
    let mut fixture = Fixture::new(&[(
        "Main.arem",
        "pub let increment x = x + 1\npub let divide x y = x / y\npub let negate x = -x\npub let subtract x y = x - y\npub let multiply x y = x * y\npub let strict x = let unused = 1 / x in 42",
    )]);
    succeeds(fixture.run("assert_eq!(generated::increment(i32::MAX), i32::MIN); assert!(std::panic::catch_unwind(|| generated::divide(1, 0)).is_err()); assert!(std::panic::catch_unwind(|| generated::divide(i32::MIN, -1)).is_err()); assert_eq!(generated::negate(i32::MIN), i32::MIN); assert_eq!(generated::subtract(i32::MIN, 1), i32::MAX); assert_eq!(generated::multiply(i32::MAX, 2), -2); assert!(std::panic::catch_unwind(|| generated::strict(0)).is_err());", false));
}

#[test]
fn separately_compiled_library_and_consumer_respect_the_overflow_configuration() {
    for checks in ["on", "off"] {
        let mut fixture = Fixture::new(&[("Main.arem", "pub let increment x = x + 1")]);
        fixture.write("generated.rs", &fixture.emit().unwrap());
        fixture.rustc(
            "generated.rs",
            &[
                "--crate-type=rlib",
                "--crate-name=arem_sample",
                "-C",
                &format!("overflow-checks={checks}"),
                "-C",
                "opt-level=3",
            ],
            "libarem_sample.rlib",
        );
        let assertion = if checks == "on" {
            "assert!(std::panic::catch_unwind(|| arem_sample::increment(i32::MAX)).is_err());"
        } else {
            "assert_eq!(arem_sample::increment(i32::MAX), i32::MIN);"
        };
        fixture.write("harness.rs", &format!("fn main() {{ {assertion} }}"));
        fixture.rustc(
            "harness.rs",
            &[
                "--extern",
                "arem_sample=libarem_sample.rlib",
                "-C",
                &format!("overflow-checks={checks}"),
            ],
            "program",
        );
        succeeds(Command::new(fixture.root.join("program")).output().unwrap());
    }
}

#[test]
fn unsupported_checked_features_get_backend_diagnostics() {
    for (source, message) in [
        (
            "pub let returned (f : I32 -> I32 -> I32 -> I32) = f",
            "higher-order function types",
        ),
        (
            "let owner = 42i32\npub let answer = (&owner, \"owned\")",
            "top-level values",
        ),
        (
            "pub let add x y = x + y\npub let partial x = let f = add x in f 1",
            "polymorphic local callable values",
        ),
        (
            "pub let f x = let rec local y = local y in local x",
            "recursive local function bindings",
        ),
        (
            "pub let f (x : I32) = let local = fun y -> y in local x",
            "polymorphic local callable values",
        ),
        (
            "pub let add x y = x + y\npub let f x = let alias = add in alias x 1",
            "first-class function values",
        ),
        (
            "pub let choose (f : I32 -> I32 -> I32 -> I32) (g : I32 -> I32 -> I32 -> I32) x = (if true then f else g) x 1 2",
            "runtime-selected library callables require a supported one- or two-stage signature",
        ),
        (
            "pub type IO<'a> = IO of (Unit -> 'a)\npub let rec action (x : Unit) : IO<Unit> = action x",
            "higher-order function types",
        ),
        (
            "pub let main = let rec loop x = loop x in loop ()",
            "IO entry points",
        ),
    ] {
        let fixture = Fixture::new(&[("Main.arem", source)]);
        let error = fixture.emit().unwrap_err();
        assert!(
            error.diagnostic.message.contains(message),
            "{source}\n{error}"
        );
        assert!(error.path.ends_with("Main.arem"));
    }
}

#[test]
fn invalid_rust_export_names_are_diagnosed_not_silently_renamed() {
    for name in ["self", "crate", "super", "foo'"] {
        let fixture = Fixture::new(&[("Main.arem", &format!("pub let {name} (x : I32) = x"))]);
        assert!(
            fixture
                .emit()
                .unwrap_err()
                .diagnostic
                .message
                .contains("cannot export")
        );
    }
}

#[test]
fn dependency_backend_errors_keep_the_original_source_location() {
    let fixture = Fixture::new(&[
        (
            "Main.arem",
            "open Shared\npub let use x = Shared.id (x + 1)",
        ),
        (
            "Shared.arem",
            "pub let id (x : I32) : I32 = let local = fun value -> value in local x",
        ),
    ]);
    let error = fixture.emit().unwrap_err();
    assert!(error.path.ends_with("Shared.arem"));
    assert!(
        error
            .diagnostic
            .message
            .contains("polymorphic local callable values")
    );
}

#[test]
fn output_is_deterministic_and_independent_of_absolute_source_paths() {
    let files = [
        ("Main.arem", "open Shared\npub let use x = add x 1"),
        ("Shared.arem", "pub let add x y = x + y"),
    ];
    let first = Fixture::new(&files);
    let second = Fixture::new(&files);
    assert_eq!(first.emit().unwrap(), second.emit().unwrap());
    assert_eq!(first.emit().unwrap(), first.emit().unwrap());
}

#[test]
fn core_functions_compile_and_run_as_native_rust_without_external_dependencies() {
    let mut fixture = Fixture::new(&[(
        "Main.arem",
        "open Core.Bool\nopen Core.Cmp\nopen Core.Num\npub let not_value value = Core.Bool.not value\npub let both a b = and_ a b\npub let either a b = or_ a b\npub let smaller a b = min a b\npub let larger a b = max a b\npub let magnitude value = abs value\npub let sign value = signum value",
    )]);
    succeeds(fixture.run("assert!(!generated::not_value(true)); assert!(generated::not_value(false)); assert!(!generated::both(true, false)); assert!(generated::both(true, true)); assert!(generated::either(false, true)); assert!(!generated::either(false, false)); assert_eq!(generated::smaller(i32::MIN, i32::MAX), i32::MIN); assert_eq!(generated::larger(i32::MIN, i32::MAX), i32::MAX); assert_eq!(generated::magnitude(-42), 42); assert_eq!(generated::magnitude(0), 0); assert_eq!(generated::sign(i32::MIN), -1); assert_eq!(generated::sign(0), 0); assert_eq!(generated::sign(i32::MAX), 1); assert_eq!(generated::magnitude(i32::MIN), i32::MIN);", true));
}

#[test]
fn core_prelude_example_emits_and_executes() {
    let mut fixture = Fixture::new(&[("Main.arem", include_str!("../../../examples/Core.arem"))]);
    succeeds(fixture.run("assert_eq!(generated::magnitude(-42), 42); assert_eq!(generated::at_least_zero(-10), 0); assert_eq!(generated::at_least_zero(10), 10); assert!(generated::is_nonzero(7)); assert!(!generated::is_nonzero(0));", false));
}

#[test]
fn standard_boolean_functions_keep_strict_argument_evaluation() {
    let mut fixture = Fixture::new(&[(
        "Main.arem",
        "open Core.Bool\npub let strict_and value = and_ false (1 / value = 0)\npub let strict_or value = or_ true (1 / value = 0)\npub let short_and value = false && (1 / value = 0)",
    )]);
    succeeds(fixture.run("assert!(std::panic::catch_unwind(|| generated::strict_and(0)).is_err()); assert!(std::panic::catch_unwind(|| generated::strict_or(0)).is_err()); assert!(!generated::short_and(0));", false));
}

#[test]
fn tree_shaking_omits_dead_imported_functions_and_entire_dead_modules() {
    let mut fixture = Fixture::new(&[
        (
            "Main.arem",
            "open Used\nopen Unused\npub let run x = Used.increment x",
        ),
        (
            "Used.arem",
            "pub let increment x = x + 1\npub let dead x = x / 0",
        ),
        ("Unused.arem", "pub let polymorphic x = x"),
    ]);
    let rust = fixture.emit().unwrap();
    assert_eq!(rust.matches("pub fn ").count(), 2);
    let checked = check_file(&fixture.root.join("Main.arem"), None).unwrap();
    let unused = checked
        .project
        .order
        .iter()
        .position(|path| path.ends_with("Unused.arem"))
        .unwrap();
    assert!(!rust.contains(&format!("mod __arem_module_{unused} {{")));
    assert_eq!(rust.matches("mod __arem_module_").count(), 2);
    succeeds(fixture.run("assert_eq!(generated::run(41), 42);", false));
}

#[test]
fn core_prelude_emits_only_the_used_wrapper_and_its_implementation() {
    let mut fixture = Fixture::new(&[(
        "Main.arem",
        "open Core.Prelude\npub let bounded x = min x 10",
    )]);
    let rust = fixture.emit().unwrap();
    assert_eq!(rust.matches("pub fn ").count(), 3); // entry -> prelude min -> comparison min
    assert_eq!(rust.matches("mod __arem_module_").count(), 3);
    assert!(!rust.contains("::core::ops::Neg::neg"));
    succeeds(fixture.run(
        "assert_eq!(generated::bounded(100), 10); assert_eq!(generated::bounded(3), 3);",
        true,
    ));
}

#[test]
fn every_public_entry_export_is_a_tree_shaking_root() {
    let fixture = Fixture::new(&[(
        "Main.arem",
        "pub let first x = x + 1\npub let second x = x - 1",
    )]);
    let rust = fixture.emit().unwrap();
    assert_eq!(rust.matches("pub fn ").count(), 2);
    assert!(rust.contains("as r#first;"));
    assert!(rust.contains("as r#second;"));
}

#[test]
fn shadowed_unreferenced_definitions_are_not_export_roots() {
    let mut fixture =
        Fixture::new(&[("Main.arem", "pub let value x = x\npub let value x = x + 2")]);
    let rust = fixture.emit().unwrap();
    assert_eq!(rust.matches("pub fn ").count(), 1);
    assert!(!rust.contains("__arem_binding_0"));
    succeeds(fixture.run("assert_eq!(generated::value(0), 2);", false));
}

#[test]
fn reachable_recursion_is_emitted_once_and_dead_recursion_is_omitted() {
    let mut fixture = Fixture::new(&[
        ("Main.arem", "open Helpers\npub let run x = count x"),
        (
            "Helpers.arem",
            "pub let rec count x = if x = 0 then 0 else count (x - 1)\npub let rec dead x = dead x",
        ),
    ]);
    assert_eq!(fixture.emit().unwrap().matches("pub fn ").count(), 2);
    succeeds(fixture.run("assert_eq!(generated::run(10), 0);", false));
}

#[test]
fn calls_in_unused_local_initializers_are_still_live_and_strict() {
    let mut fixture = Fixture::new(&[
        (
            "Main.arem",
            "open Helpers\npub let run x = let ignored = explode x in 42",
        ),
        (
            "Helpers.arem",
            "pub let explode x = 1 / x\npub let unrelated x = x + 1",
        ),
    ]);
    let rust = fixture.emit().unwrap();
    assert_eq!(rust.matches("pub fn ").count(), 2);
    assert!(rust.contains("::core::ops::Div::div"));
    succeeds(fixture.run("assert_eq!(generated::run(1), 42); assert!(std::panic::catch_unwind(|| generated::run(0)).is_err());", false));
}

#[test]
fn tree_shaking_never_hides_frontend_errors_in_unused_imports() {
    let fixture = Fixture::new(&[
        ("Main.arem", "open Broken\npub let run x = x + 1"),
        ("Broken.arem", "pub let unused (x : I32) = x + true"),
    ]);
    let error = fixture.emit().unwrap_err();
    assert!(error.path.ends_with("Broken.arem"));
    assert!(error.diagnostic.message.contains("type mismatch"));
}

#[test]
fn unsupported_top_level_initializers_are_not_silently_discarded() {
    for source in [
        "open Core.IO\npub let unused = (1 / 0, (\"owned\", pure ()))",
        "open Core.Option\npub type Holder<'a> = { value: 'a }\npub let unused = { value = None }",
        "pub type Holder<'a> = { value: 'a }\nlet base = 42i32\npub let unused : Holder<(&I32)> = { value = &base }",
        "pub type Payload<'a> = Wrapped of 'a\nlet base = 42i32\npub let unused : Payload<(&I32)> = Wrapped (&base)",
    ] {
        let fixture = Fixture::new(&[
            ("Main.arem", "open Helpers\npub let run x = x + 1"),
            ("Helpers.arem", source),
        ]);
        let error = fixture.emit().unwrap_err();
        assert!(error.path.ends_with("Helpers.arem"));
        assert!(
            error.diagnostic.message.contains("top-level values"),
            "{error}"
        );
    }
}

#[test]
fn explicit_library_initialization_feeds_instance_functions_in_source_order() {
    let mut fixture = Fixture::new(&[
        (
            "Main.arem",
            r#"
open Core.IO
open Shared
foreign observe : I32 -> IO<I32> = rust "probe::observe"

pub let increment (value : I32) = value + 1
let stage = unsafe_perform_io (observe (Shared.snapshot 0))
pub let answer = unsafe_perform_io (observe (increment stage))
let unused = unsafe_perform_io (observe 0)
let combine (offset : I32) = Shared.snapshot offset + stage
pub let score offset = combine offset
pub let with_score value = (score 1, value)
"#,
        ),
        (
            "Shared.arem",
            r#"
open Core.IO
foreign observe : I32 -> IO<I32> = rust "probe::observe"
pub let start = unsafe_perform_io (observe 1)
pub let snapshot (offset : I32) = start + offset
"#,
        ),
    ]);
    let checked = check_file(&fixture.root.join("Main.arem"), None).unwrap();
    let rust = aremc::codegen::emit_rust_no_std(&checked).unwrap();
    assert!(!rust.contains("extern crate alloc"));
    fixture.write("generated.rs", &rust);
    fixture.write(
        "probe.rs",
        r#"
#![no_std]
use core::sync::atomic::{AtomicI32, Ordering};
pub static CALLS: AtomicI32 = AtomicI32::new(0);
pub fn observe(value: i32) -> i32 {
    value * 10 + CALLS.fetch_add(1, Ordering::Relaxed) + 1
}
"#,
    );
    fixture.rustc("probe.rs", &["--crate-type=rlib"], "libprobe.rlib");
    fixture.rustc(
        "generated.rs",
        &[
            "--crate-type=rlib",
            "--crate-name=library",
            "--extern",
            "probe=libprobe.rlib",
        ],
        "liblibrary.rlib",
    );
    fixture.write(
        "consumer.rs",
        r#"
use library::__arem_initialization::initialize;
use std::sync::atomic::Ordering;

fn main() {
    let calls = || probe::CALLS.load(Ordering::Relaxed);
    assert_eq!(library::increment(41), 42);
    assert_eq!(calls(), 0);
    let first = initialize();
    assert_eq!(first.answer(), 1133);
    assert_eq!(first.score(1), 124);
    assert_eq!(first.with_score(String::from("owned")), (124, String::from("owned")));
    assert_eq!(first.answer(), 1133);
    assert_eq!(calls(), 4);
    let second = initialize();
    assert_eq!(second.answer(), 1577);
    assert_eq!(second.score(1), 172);
    assert_eq!(first.score(1), 124);
    assert_eq!(first.answer(), 1133);
    assert_eq!(calls(), 8);
}
"#,
    );
    fixture.rustc(
        "consumer.rs",
        &[
            "--extern",
            "library=liblibrary.rlib",
            "--extern",
            "probe=libprobe.rlib",
            "-L",
            "dependency=.",
        ],
        "consumer",
    );
    succeeds(
        Command::new(fixture.root.join("consumer"))
            .output()
            .unwrap(),
    );
}

#[test]
fn initialized_strings_are_owned_per_instance_and_borrowed_without_cloning() {
    run_initialized_value_consumer(
        r#"
open Core.IO
foreign create : Unit -> IO<String> = rust "probe::create"

pub let title = unsafe_perform_io (create ())
let borrow_title (_ : Unit) : &String = &title
pub let read_title (_ : Unit) : &String = borrow_title ()
pub let ready = let borrowed = read_title () in true
"#,
        r#"
use library::__arem_initialization::initialize;
use std::sync::atomic::Ordering::Relaxed;

fn main() {
    assert_eq!(probe::CALLS.load(Relaxed), 0);
    let first = initialize();
    let title: &String = first.title();
    assert!(first.ready());
    assert_eq!(title, "first");
    assert_eq!(title.as_ptr() as usize, probe::LAST_BUFFER.load(Relaxed));
    assert!(std::ptr::eq(title, first.read_title(())));
    assert_eq!(probe::CALLS.load(Relaxed), 1);

    let second = initialize();
    assert_eq!(second.title(), "second");
    assert_eq!(second.title().as_ptr() as usize, probe::LAST_BUFFER.load(Relaxed));
    assert_eq!(title, "first");
    assert!(std::ptr::eq(title, first.title()));
    assert_eq!(probe::CALLS.load(Relaxed), 2);
}
"#,
    );
}

#[test]
fn initialized_records_are_owned_per_instance_and_borrowed_without_cloning() {
    run_initialized_value_consumer(
        r#"
open Core.IO
foreign create : Unit -> IO<String> = rust "probe::create"

pub type Report<'a> = { pub payload: 'a; pub revision: I32 }

pub let report : Report<String> =
  { payload = unsafe_perform_io (create ()); revision = 42 }

let borrow_report (_ : Unit) : &Report<String> = &report
pub let read_report (_ : Unit) : &Report<String> = borrow_report ()
pub let revision = *(read_report ()).revision
"#,
        r#"
use library::__arem_initialization::initialize;
use std::sync::atomic::Ordering::Relaxed;

fn main() {
    assert_eq!(probe::CALLS.load(Relaxed), 0);
    let first = initialize();
    let report: &library::Report<String> = first.report();
    assert_eq!(first.revision(), 42);
    assert_eq!(report.payload, "first");
    assert_eq!(report.payload.as_ptr() as usize, probe::LAST_BUFFER.load(Relaxed));
    assert!(std::ptr::eq(report, first.read_report(())));
    assert_eq!(probe::CALLS.load(Relaxed), 1);

    let second = initialize();
    assert!(!std::ptr::eq(report, second.report()));
    assert_eq!(second.report().payload, "second");
    assert_eq!(second.report().payload.as_ptr() as usize, probe::LAST_BUFFER.load(Relaxed));
    assert_eq!(report.payload, "first");
    assert_eq!(probe::CALLS.load(Relaxed), 2);
}
"#,
    );
}

#[test]
fn initialized_algebraic_values_preserve_order_and_borrow_owned_payloads() {
    run_initialized_value_consumer(
        r#"
open Core.IO
foreign create : Unit -> IO<String> = rust "probe::create"
foreign mark : U32 -> IO<U32> = rust "probe::mark"

pub type Report<'a> = Ready of ('a * U32) | Skipped of 'a

let before = unsafe_perform_io (mark 1u32)
pub let report : Report<String> =
  let code = unsafe_perform_io (mark (before + 1u32)) in
  Ready (unsafe_perform_io (create ()), code)

let report_code (_ : Unit) : U32 =
  match &report with | Ready (_, code) -> *code | Skipped _ -> 0u32
pub let after = unsafe_perform_io (mark (report_code () + 1u32))

pub let read_report (_ : Unit) : &Report<String> = &report
pub let payload (_ : Unit) : &String =
  match read_report () with | Ready (text, _) -> text | Skipped text -> text
"#,
        r#"
use library::__arem_initialization::initialize;
use std::sync::atomic::Ordering::Relaxed;

fn main() {
    assert_eq!(probe::MARKS.load(Relaxed), 0);
    assert_eq!(probe::CALLS.load(Relaxed), 0);

    let first = initialize();
    let report: &library::Report<String> = first.report();
    let library::Report::Ready((payload, code)) = report else { panic!("expected Ready") };
    assert_eq!(*code, 2);
    assert_eq!(first.after(), 3);
    assert_eq!(probe::MARKS.load(Relaxed), 123);
    assert_eq!(probe::CALLS.load(Relaxed), 1);
    assert_eq!(payload, "first");
    assert_eq!(payload.as_ptr() as usize, probe::LAST_BUFFER.load(Relaxed));
    assert!(core::ptr::eq(report, first.read_report(())));
    assert!(core::ptr::eq(payload, first.payload(())));

    let second = initialize();
    assert_eq!(probe::MARKS.load(Relaxed), 123123);
    assert_eq!(probe::CALLS.load(Relaxed), 2);
    assert_eq!(second.payload(()), "second");
    assert_eq!(second.payload(()).as_ptr() as usize, probe::LAST_BUFFER.load(Relaxed));
    assert_eq!(payload, "first");
    assert!(!core::ptr::eq(report, second.report()));
    assert!(core::ptr::eq(payload, first.payload(())));
    assert_eq!(probe::MARKS.load(Relaxed), 123123);
    assert_eq!(probe::CALLS.load(Relaxed), 2);
}
"#,
    );
}

#[test]
fn native_trait_methods_borrow_initialized_state_from_the_given_instance() {
    run_initialized_value_consumer(
        r#"
open Core.IO
foreign create : Unit -> IO<String> = rust "probe::create"
foreign mark : U32 -> IO<U32> = rust "probe::mark"

pub trait Metadata {
  let label : Self -> &String;
  let revision : Self -> U32;
  let enabled : Self -> Bool
}

let base_revision = unsafe_perform_io (mark 1u32)
let title = unsafe_perform_io (create ())
let borrow_title (_ : Unit) : &String = &title

impl Metadata for Bool {
  let label _ = borrow_title ();
  let revision flag = if flag then base_revision else 0u32;
  let enabled flag = flag
}

pub let ready = unsafe_perform_io (mark (Metadata.revision true + 1u32))
pub let read_title (_ : Unit) : &String = Metadata.label true
"#,
        r#"
use library::{Metadata, __arem_initialization::{Instance, initialize}};
use core::sync::atomic::Ordering::Relaxed;

fn read<T: Metadata>(instance: &Instance, target: T) -> &String {
    T::label(instance, target)
}

fn main() {
    assert!(<bool as Metadata>::enabled(true));
    assert_eq!(probe::MARKS.load(Relaxed), 0);
    assert_eq!(probe::CALLS.load(Relaxed), 0);

    let first = initialize();
    let first_title = read(&first, true);
    assert_eq!(first.ready(), 2);
    assert_eq!(<bool as Metadata>::revision(&first, true), 1);
    assert_eq!(probe::MARKS.load(Relaxed), 12);
    assert_eq!(first_title, "first");
    assert_eq!(first_title.as_ptr() as usize, probe::LAST_BUFFER.load(Relaxed));
    assert!(core::ptr::eq(first_title, first.read_title(())));

    let second = initialize();
    let second_title = read(&second, false);
    assert_eq!(second_title, "second");
    assert_eq!(second_title.as_ptr() as usize, probe::LAST_BUFFER.load(Relaxed));
    assert_eq!(first_title, "first");
    assert!(core::ptr::eq(first_title, read(&first, false)));
    assert!(core::ptr::eq(second_title, second.read_title(())));
    assert_eq!(probe::MARKS.load(Relaxed), 1212);
    assert_eq!(probe::CALLS.load(Relaxed), 2);
}
"#,
    );
}

#[test]
fn generic_arem_trait_dispatch_borrows_the_supplied_instance() {
    run_initialized_value_consumer(
        r#"
open Core.IO
foreign create : Unit -> IO<String> = rust "probe::create"

pub trait Read { let read : Self -> &String }
pub trait Forward { let forward : Self -> &String }
pub let title = unsafe_perform_io (create ())

impl Read for Bool { let read _ = &title }

let dispatch value = Read.read value
pub let read value = dispatch value
pub let read_pair value = (dispatch value, &title)

impl Forward for Bool { let forward flag = dispatch flag }
pub let through value = Forward.forward value
"#,
        r#"
use library::{Forward, Read, __arem_initialization::{Instance, initialize}};
use core::sync::atomic::Ordering::Relaxed;

struct Host(String);

impl Read for Host {
    fn read(instance: &Instance, target: Self) -> &String {
        assert_eq!(target.0, "host");
        instance.title()
    }
}

fn main() {
    assert_eq!(probe::CALLS.load(Relaxed), 0);
    let first = initialize();
    let first_title = first.read(true);
    assert_eq!(first_title, "first");
    assert_eq!(first_title.as_ptr() as usize, probe::LAST_BUFFER.load(Relaxed));
    assert_eq!(probe::CALLS.load(Relaxed), 1);
    let second = initialize();
    let second_title = second.through(false);
    assert_eq!(second_title, "second");
    assert_eq!(second_title.as_ptr() as usize, probe::LAST_BUFFER.load(Relaxed));
    assert!(!core::ptr::eq(first_title, second_title));

    let (via_trait, direct) = first.read_pair(Host(String::from("host")));
    assert!(core::ptr::eq(via_trait, first_title));
    assert!(core::ptr::eq(direct, first_title));
    assert!(core::ptr::eq(first.through(true), first_title));
    assert!(core::ptr::eq(<bool as Forward>::forward(&second, true), second_title));
    assert!(core::ptr::eq(second.read(Host("host".into())), second_title));
    assert_eq!(probe::CALLS.load(Relaxed), 2);
}
"#,
    );
}

#[test]
fn initializers_cannot_dispatch_generically_before_an_instance_exists() {
    let fixture = Fixture::new(&[(
        "Main.arem",
        "pub trait Read { let read : Self -> I32 }\n\
         let base = 42i32\n\
         impl Read for Bool { let read _ = base }\n\
         let read value = Read.read value\n\
         pub let early = read true",
    )]);
    let error = fixture.emit().unwrap_err();
    assert!(
        error
            .diagnostic
            .message
            .contains("before its instance exists")
    );
    assert!(error.path.ends_with("Main.arem"));
}

#[test]
fn initialized_tuples_preserve_order_and_borrow_owned_elements() {
    run_initialized_value_consumer(
        r#"
open Core.IO
foreign create : Unit -> IO<String> = rust "probe::create"
foreign mark : U32 -> IO<U32> = rust "probe::mark"

pub type Status = Ready of U32 | Skipped

let before = unsafe_perform_io (mark 1u32)
pub let snapshot : U32 * (String * Status) =
  (unsafe_perform_io (mark (before + 1u32)),
   (unsafe_perform_io (create ()), Ready (unsafe_perform_io (mark 3u32))))

let snapshot_code (_ : Unit) : U32 =
  match &snapshot with | (code, _) -> *code
pub let after = unsafe_perform_io (mark (snapshot_code () + 2u32))
let unused = (unsafe_perform_io (mark 5u32), ())

pub let read_snapshot (_ : Unit) : &(U32 * (String * Status)) = &snapshot
pub let payload (_ : Unit) : &String =
  match read_snapshot () with | (_, (text, _)) -> text
"#,
        r#"
use library::__arem_initialization::initialize;
use std::sync::atomic::Ordering::Relaxed;

fn main() {
    assert_eq!(probe::MARKS.load(Relaxed), 0);
    assert_eq!(probe::CALLS.load(Relaxed), 0);

    let first = initialize();
    let snapshot: &(u32, (String, library::Status)) = first.snapshot();
    let (code, (payload, status)) = snapshot;
    assert_eq!(*code, 2);
    assert!(matches!(status, library::Status::Ready(3)));
    assert_eq!(first.after(), 4);
    assert_eq!(probe::MARKS.load(Relaxed), 12345);
    assert_eq!(probe::CALLS.load(Relaxed), 1);
    assert_eq!(payload, "first");
    assert_eq!(payload.as_ptr() as usize, probe::LAST_BUFFER.load(Relaxed));
    assert!(core::ptr::eq(snapshot, first.read_snapshot(())));
    assert!(core::ptr::eq(payload, first.payload(())));

    let second = initialize();
    assert_eq!(second.payload(()), "second");
    assert_eq!(second.payload(()).as_ptr() as usize, probe::LAST_BUFFER.load(Relaxed));
    assert!(!core::ptr::eq(snapshot, second.snapshot()));
    assert_eq!(payload, "first");
    assert!(core::ptr::eq(payload, first.payload(())));
    assert_eq!(probe::MARKS.load(Relaxed), 1234512345);
    assert_eq!(probe::CALLS.load(Relaxed), 2);
}
"#,
    );
}

fn run_initialized_value_consumer(source: &str, consumer: &str) {
    let mut fixture = Fixture::new(&[("Main.arem", source)]);
    let checked = check_file(&fixture.root.join("Main.arem"), None).unwrap();
    let generated = aremc::codegen::emit_rust_no_std(&checked).unwrap();
    assert!(generated.contains("extern crate alloc"));
    fixture.write("generated.rs", &generated);
    fixture.write(
        "probe.rs",
        r#"
#![no_std]
extern crate alloc;
use alloc::string::String;
use core::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

pub static CALLS: AtomicUsize = AtomicUsize::new(0);
pub static LAST_BUFFER: AtomicUsize = AtomicUsize::new(0);
pub static MARKS: AtomicU32 = AtomicU32::new(0);

pub fn mark(stage: u32) -> u32 {
    // The consumer initializes its instances on one thread.
    let trace = MARKS.load(Ordering::Relaxed);
    MARKS.store(trace * 10 + stage, Ordering::Relaxed);
    stage
}

pub fn create() -> String {
    let text = String::from(if CALLS.fetch_add(1, Ordering::Relaxed) == 0 { "first" } else { "second" });
    LAST_BUFFER.store(text.as_ptr() as usize, Ordering::Relaxed);
    text
}
"#,
    );
    fixture.rustc("probe.rs", &["--crate-type=rlib"], "libprobe.rlib");
    fixture.rustc(
        "generated.rs",
        &[
            "--crate-type=rlib",
            "--crate-name=library",
            "--extern",
            "probe=libprobe.rlib",
        ],
        "liblibrary.rlib",
    );
    fixture.write("consumer.rs", consumer);
    fixture.rustc(
        "consumer.rs",
        &[
            "--extern",
            "library=liblibrary.rlib",
            "--extern",
            "probe=libprobe.rlib",
            "-L",
            "dependency=.",
        ],
        "consumer",
    );
    succeeds(
        Command::new(fixture.root.join("consumer"))
            .output()
            .unwrap(),
    );
}

#[test]
fn conditional_call_edges_are_conservative_not_constant_folded() {
    let mut fixture = Fixture::new(&[
        (
            "Main.arem",
            "open Helpers\npub let run x = if true then live x else other x",
        ),
        (
            "Helpers.arem",
            "pub let live x = x + 1\npub let other x = x * 2",
        ),
    ]);
    let rust = fixture.emit().unwrap();
    assert_eq!(rust.matches("pub fn ").count(), 3);
    assert!(rust.contains("::core::ops::Mul::mul"));
    succeeds(fixture.run("assert_eq!(generated::run(1), 2);", false));
}

#[test]
fn shared_callees_are_emitted_once_across_multiple_export_roots() {
    let mut fixture = Fixture::new(&[
        (
            "Main.arem",
            "open Shared\npub let first x = increment x\npub let second x = increment x",
        ),
        ("Shared.arem", "pub let increment x = x + 1"),
    ]);
    let rust = fixture.emit().unwrap();
    assert_eq!(rust.matches("pub fn ").count(), 3);
    assert_eq!(rust.matches("::core::ops::Add::add").count(), 1);
    succeeds(fixture.run(
        "assert_eq!(generated::first(41), 42); assert_eq!(generated::second(0), 1);",
        false,
    ));
}

#[test]
fn parameter_shadowing_does_not_keep_an_unrelated_imported_function() {
    let mut fixture = Fixture::new(&[
        (
            "Main.arem",
            "open Shared\npub let run (increment : I32) = increment + 1",
        ),
        ("Shared.arem", "pub let increment x = x + 10"),
    ]);
    assert_eq!(fixture.emit().unwrap().matches("pub fn ").count(), 1);
    succeeds(fixture.run("assert_eq!(generated::run(41), 42);", false));
}

#[test]
fn only_pub_entry_bindings_are_rust_exports_but_private_helpers_remain_callable() {
    let mut fixture = Fixture::new(&[(
        "Main.arem",
        "let hidden x = x + 1\nlet dead x = x * 100\npub let visible x = hidden x",
    )]);
    let rust = fixture.emit().unwrap();
    assert!(rust.contains("as r#visible;"));
    assert!(!rust.contains("as r#hidden;"));
    assert!(!rust.contains("as r#dead;"));
    assert_eq!(rust.matches("pub fn ").count(), 2);
    succeeds(fixture.run("assert_eq!(generated::visible(41), 42);", true));
    let fixture = Fixture::new(&[("Main.arem", "let hidden x = x + 1")]);
    assert!(!fixture.emit().unwrap().contains("pub fn "));
}
