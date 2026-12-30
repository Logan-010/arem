//! Portable IO and deferred-action code generation tests.

use super::*;

#[test]
fn nested_binds_preserve_deferred_io_and_short_circuit_each_layer() {
    let mut fixture = Fixture::new(&[(
        "Main.arem",
        r#"
open Core.IO
open Core.Option (Option, Option (Some, None))
open Core.Result (Result, Result (Ok, Err))

pub let sequence (action : IO<Result<Option<I32>, String>>) (divisor : I32) =
  let*** value = action in
  pure (Ok (Some (value / divisor)))

pub let flatten (action : IO<IO<I32>>) =
  let** value = action in pure value

pub let present (value : I32) : Result<Option<I32>, String> = Ok (Some value)
pub let missing (_ : Unit) : Result<Option<I32>, String> = Ok None
pub let get (option : Option<I32>) = match option with | Some value -> value | None -> -1
"#,
    )]);
    succeeds(fixture.run(
        r#"
use generated::__arem_io::{defer, unsafe_perform_io};
let dropped = generated::sequence(defer(|()| panic!("early IO")), 0);
drop(dropped);
let failed = generated::sequence(defer(|()| Err(String::from("first error"))), 0);
assert!(matches!(unsafe_perform_io(failed), Err(error) if error == "first error"));
let absent = generated::sequence(defer(generated::missing), 0);
assert_eq!(generated::get(unsafe_perform_io(absent).unwrap()), -1);
let count = std::cell::Cell::new(0);
let present = generated::sequence(defer(|()| { count.set(count.get() + 1); generated::present(42) }), 2);
assert_eq!(count.get(), 0);
assert_eq!(generated::get(unsafe_perform_io(present).unwrap()), 21);
assert_eq!(count.get(), 1);
assert_eq!(unsafe_perform_io(generated::flatten(defer(|()| defer(|()| 31)))), 31);
"#,
        true,
    ));
}

#[test]
fn library_io_runs_actions_before_continuation_locals_are_dropped() {
    let mut fixture = Fixture::new(&[(
        "Main.arem",
        r#"
open Core.IO
open Core.Option (Option (Some, None))
foreign is_empty : &String -> IO<Bool> = rust "alloc::string::String::is_empty"
pub let check (text : String) =
  let* value = pure text in
  match Some value with
  | Some local -> let label = local in is_empty (&label)
  | None -> pure true
"#,
    )]);
    fixture.write("generated.rs", &fixture.emit().unwrap());
    fixture.rustc(
        "generated.rs",
        &["--crate-type=rlib", "--crate-name=actions"],
        "libactions.rlib",
    );
    fixture.write(
        "consumer.rs",
        r#"
fn main() {
    let run = actions::__arem_io::unsafe_perform_io;
    assert!(!run(actions::check(String::from("borrowed"))));
    assert!(run(actions::check(String::new())));
}
"#,
    );
    fixture.rustc(
        "consumer.rs",
        &["--extern", "actions=libactions.rlib"],
        "consumer",
    );
    succeeds(
        Command::new(fixture.root.join("consumer"))
            .output()
            .unwrap(),
    );
}

#[test]
fn no_std_libraries_compile_and_link_from_separate_rust_consumers() {
    for (source, assertions, allocated) in [
        (
            "pub let magnitude (value : I32) : I32 = abs value",
            "assert_eq!(arem_sample::magnitude(-42), 42);",
            false,
        ),
        (
            "open Alloc.String (from)\npub let text (_ : Unit) : String = (String.from \"portable\")\npub let identity (value : String) : String = value",
            "assert_eq!(arem_sample::identity(arem_sample::text(())), \"portable\");",
            true,
        ),
        (
            "unopen Core.Prelude\nlet dead (_ : Unit) : Str = \"unused\"\npub let text (_ : Unit) : Str = \"portable\"",
            "assert_eq!(arem_sample::text(()), \"portable\");",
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
open Alloc.String (from)
open Core.IO
open Core.Result
open Std.IO

type Settings = { value: I32 }
let settings =
  let written = unsafe_perform_io (Std.IO.print_line (String.from "initialized")) in
  { value = 42i32 }

pub let report fail =
  let* written = Std.IO.print_line (String.from "executed") in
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

#[test]
fn nested_io_signatures_defer_each_stage_for_rust_consumers() {
    let mut fixture = Fixture::new(&[(
        "Main.arem",
        r#"
open Alloc.String (from)
open Core.IO
open Core.Result
open Std.IO

pub let request (reject : Bool) : IO<IO<Result<I32, Bool>>> =
  let* _ = Std.IO.print_line (String.from "outer") in
  pure (let* _ = Std.IO.print_line (String.from "inner") in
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
fn generic_foreign_libraries_split_lifetime_and_type_parameters() {
    let mut fixture = Fixture::new(&[(
        "Main.arem",
        r#"
open Core.IO
pub foreign is_empty<lifetime 'a> : &'a String -> IO<Bool> = rust "std::string::String::is_empty"
pub foreign identity<'a> : 'a -> IO<'a> = rust "core::convert::identity"
"#,
    )]);
    let checked = check_file(&fixture.root.join("Main.arem"), None).unwrap();
    let rust = emit_rust(&checked).unwrap();
    assert!(
        rust.contains(
            "pub fn r#is_empty<'l0>(__arem_local_0: &'l0 ::std::string::String) \
             -> super::__arem_io::IO<impl ::core::ops::FnOnce(()) -> bool>"
        ),
        "{rust}"
    );
    assert!(
        rust.contains(
            "pub fn r#identity<T0>(__arem_local_0: T0) \
             -> super::__arem_io::IO<impl ::core::ops::FnOnce(()) -> T0>"
        ),
        "{rust}"
    );
    fixture.write("generated.rs", &rust);
    fixture.rustc(
        "generated.rs",
        &["--crate-type=rlib", "--crate-name=actions"],
        "libactions.rlib",
    );
    fixture.write(
        "consumer.rs",
        r#"
use actions::__arem_io::unsafe_perform_io;

fn main() {
    let text = String::from("hello");
    let empty: bool = unsafe_perform_io(actions::is_empty(&text));
    assert!(!empty);
    let empty: bool = unsafe_perform_io(actions::is_empty(&String::new()));
    assert!(empty);
    let value: i32 = unsafe_perform_io(actions::identity(42));
    assert_eq!(value, 42);
}
"#,
    );
    fixture.rustc(
        "consumer.rs",
        &["--extern", "actions=libactions.rlib", "-L", "dependency=."],
        "consumer",
    );
    succeeds(
        Command::new(fixture.root.join("consumer"))
            .output()
            .unwrap(),
    );
}
