use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
mod support;

use aremc::executable::emit_rust_bin;
use aremc::project::check_file;

static NEXT: AtomicU64 = AtomicU64::new(0);

#[test]
fn hosted_library_emits_native_async_operations_and_unit_binds() {
    let mut fixture = Fixture::new(
        r#"
open Core.IO (IO, pure)
foreign async marker : Unit -> I32 = rust "crate::marker"
pub pure foreign trait DebugValue = rust "core::fmt::Debug" {}
foreign async show<'a : DebugValue> : 'a -> String = rust "crate::show"
foreign pure macro read_number = rust "crate::read_number"
let async echo (message : String) : String = message
pub let async start (message : String) : String =
  let pending = async (await (echo message)) in
  await (pending)
pub let async ready (value : 'a) : 'a =
  let _ = await (marker ()) in
  value
pub let async bounded<'a : DebugValue> (value : 'a) : String =
  await (show value)
pub let read_recipe (_ : Unit) = unsafe (async ((read_number : I32)))
pub let ignore (number : I32) : IO<Unit> =
  let* _ = pure number in
  let* () = pure () in
  pure ()
"#,
    );
    let checked = check_file(&fixture.root.join("Main.arem"), None).unwrap();
    let mut rust = aremc::codegen::emit_rust(&checked).unwrap();
    rust.push_str(
        r#"
async fn marker() -> i32 { 42 }
async fn show<T: std::fmt::Debug>(value: T) -> String { format!("{value:?}") }
#[macro_export]
macro_rules! read_number {
    () => { *(&42_i32 as *const i32) };
}

fn main() {
    use std::future::Future;
    use std::task::{Context, Poll, Waker};
    let mut pending = std::pin::pin!(__arem_future::into_future(start(String::from("Arem"))));
    let mut cx = Context::from_waker(Waker::noop());
    assert_eq!(pending.as_mut().poll(&mut cx), Poll::Ready(String::from("Arem")));
    let mut pending = std::pin::pin!(__arem_future::into_future(ready(42u32)));
    assert_eq!(pending.as_mut().poll(&mut cx), Poll::Ready(42));
    let mut pending = std::pin::pin!(__arem_future::into_future(bounded(42u32)));
    assert_eq!(pending.as_mut().poll(&mut cx), Poll::Ready(String::from("42")));
    let mut pending = std::pin::pin!(__arem_future::into_future(read_recipe(())));
    assert_eq!(pending.as_mut().poll(&mut cx), Poll::Ready(42));
    __arem_io::unsafe_perform_io(ignore(42));
}
"#,
    );
    assert!(
        Command::new(fixture.compile_rust(&rust))
            .status()
            .unwrap()
            .success()
    );
}

#[test]
fn hosted_library_can_spawn_and_join_a_worker() {
    let mut fixture = Fixture::new(
        r#"
open Core.IO (IO)
open Core.Result (Result)
open Std.Concurrent (Thread, Worker, forkOS, new, take)
open Std.IO (IoError)
pub let start (message : String) : IO<Result<Thread<String>, IoError>> =
  let worker : Worker<String> = fun once _ ->
    let* cell = new message in
    take (&cell)
  in forkOS worker
"#,
    );
    let checked = check_file(&fixture.root.join("Main.arem"), None).unwrap();
    let mut rust = aremc::codegen::emit_rust(&checked).unwrap();
    rust.push_str(
        r#"
fn main() {
    let action = start(String::from("owned by the worker"));
    let thread = __arem_io::unsafe_perform_io(action).unwrap();
    assert_eq!(thread.join().unwrap(), "owned by the worker");
}
"#,
    );
    assert!(
        Command::new(fixture.compile_rust(&rust))
            .status()
            .unwrap()
            .success()
    );
}

#[test]
fn workers_cannot_capture_thread_local_values_or_stack_borrows() {
    for (worker, code) in [
        ("fun once _ -> let local = value in pure ()", "E0277"),
        ("fun once _ -> pure (clone borrowed)", "E0597"),
    ] {
        let source = format!(
            r#"
open Alloc.String (from)
open Core.IO (IO, pure)
open Core.Clone (clone)
open Std.Concurrent (forkOS)
foreign type Local<'a> = rust "std::rc::Rc"
foreign local : I32 -> IO<Local<I32>> = rust "std::rc::Rc::new"
let main =
  let* value = local 42i32 in
  let text = (String.from "stack") in
  let borrowed = &text in
  let* _ = forkOS ({worker}) in
  pure ()
"#
        );
        let mut fixture = Fixture::new(&source);
        let rust = fixture.emit().unwrap();
        fixture.write("generated.rs", &rust);
        let metadata = fixture.root.join("generated.rmeta");
        fixture.files.push(metadata.clone());
        let output = Command::new("rustc")
            .args(["--edition=2024", "--emit=metadata", "-o"])
            .arg(metadata)
            .arg(fixture.root.join("generated.rs"))
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && stderr.contains(code),
            "{stderr}"
        );
    }
}

#[test]
fn selective_imports_and_unopen_compile_with_definition_site_scopes() {
    let mut fixture = Fixture::new(
        "open Alloc.String (from)\nopen Std.IO (print_line)\nopen Library (Box, Box (Box), render)\nlet first = Box (String.from \"selected\")\nlet captured value = render value\nunopen Library (Box, Box (Box), render)\nlet second = Library.Box (String.from \"qualified\")\nlet render value = print_line (String.from \"local\")\nunopen Library\nlet main = let* _ = captured first in let* _ = Library.render second in render ()",
    );
    fixture.write("Library.arem", "open Std.IO (print_line)\npub type Box<'a> = Box of 'a\npub let render action = match action with | Box value -> print_line value");
    fixture.stdout("selected\nqualified\nlocal\n");
}

#[test]
fn public_open_reexports_resolve_and_run_through_intermediate_modules() {
    let mut fixture = Fixture::new(
        "open Alloc.String (from)\nopen Std.IO (print_line)\nopen Facade\nlet shown = describe text\nlet main = let* _ = print_line shown in print_line (render (Tag (String.from \"tagged\")))",
    );
    fixture.write(
        "Facade.arem",
        "open public Library (text, describe, render, Tag, Tag (Tag))",
    );
    fixture.write(
        "Library.arem",
        "open Alloc.String (from)\npub type Tag = Tag of String\npub let text = (String.from \"shared\")\npub let describe value = value\npub let render tag = match tag with | Tag name -> name",
    );
    fixture.stdout("shared\ntagged\n");
    // The facade only re-exports what it selects; unselected names stay
    // unreachable through it.
    let mut fixture = Fixture::new(
        "open Std.IO (print_line)\nopen Facade\nlet leaked = secret\nlet main = print_line leaked",
    );
    fixture.write("Facade.arem", "open public Library (text)");
    fixture.write(
        "Library.arem",
        "open Alloc.String (from)\npub let text = (String.from \"open\")\npub let secret = (String.from \"hidden\")",
    );
    let error = fixture.emit().unwrap_err();
    assert!(error.contains("`secret`"), "{error}");
}

#[test]
fn public_open_reexport_chains_execute_end_to_end() {
    let mut fixture =
        Fixture::new("open Std.IO (print_line)\nopen Third\nlet main = print_line value");
    fixture.write("Third.arem", "open public Second");
    fixture.write("Second.arem", "open public First");
    fixture.write("First.arem", "open public Library");
    fixture.write(
        "Library.arem",
        "open Alloc.String (from)\npub let value = (String.from \"three hops\")",
    );
    fixture.stdout("three hops\n");
}

#[test]
fn direct_unary_recursion_with_captures_does_not_allocate() {
    let mut fixture = Fixture::new(
        r#"
open Core.IO
foreign pure macro check = rust "crate::check"
let offset = 2i32
let rec sum n = if n = 0 then offset else n + sum (n - 1)
let rec even n = if n = 0 then offset else odd (n - 1)
and odd n = if n = 0 then 0 else even (n - 1)
let answer = (check (sum 10 + even 12) 59 : Unit)
let main = pure ()
"#,
    );
    assert_no_allocations(&mut fixture, "");
}

#[test]
fn saturated_curried_recursion_does_not_allocate() {
    let mut fixture = Fixture::new(
        r#"
open Core.IO
foreign pure macro check = rust "crate::check"
type Token = Token of I32
let offset = 2i32
let rec sum n total bias =
  if n = 0 then total + bias + offset else sum (n - 1) (total + n) bias
let rec even (n, carry) (token : Token) =
  if n = 0 then match token with | Token value -> value + carry + offset
  else odd (n - 1, carry + 1) token
and odd (n, carry) (token : Token) =
  if n = 0 then 0 else even (n - 1, carry + 1) token
let rec inspect = fun once (token : Token) n ->
  match &token with
  | Token value -> if n = 0 then *value else inspect (Token (1 + *value)) (n - 1)
let total = (check ((sum 10 : I32 -> I32 -> I32) 0 1) 58 : Unit)
let parity = (check (even (12, 0) (Token 7)) 21 : Unit)
let owned = (check (inspect (Token 31) 11) 42 : Unit)
let main = pure ()
"#,
    );
    assert_no_allocations(&mut fixture, "");
}

#[test]
fn deep_self_tail_recursion_uses_constant_stack_without_allocations() {
    let mut fixture = Fixture::new(
        r#"
open Core.IO
foreign pure macro check = rust "crate::check"
let offset = 2i32
let rec count (remaining, total) =
  match remaining with
  | 0 -> total + offset
  | n ->
    let next = total + 1 in
    if n > 0 then count (n - 1, next) else count (n + 1, next)
let positive = (check (count (1000000, 0)) 1000002 : Unit)
let negative = (check (count (-1000000, 0)) 1000002 : Unit)
let main = pure ()
"#,
    );
    assert_no_allocations(&mut fixture, "");
}

#[test]
fn curried_self_tail_calls_use_bounded_stack_and_evaluate_arguments_in_order() {
    let mut fixture = Fixture::new(
        r#"
open Core.IO
foreign pure macro check = rust "crate::check"
foreign mark_left : Unit -> IO<Unit> = rust "crate::mark_left"
foreign mark_right : Unit -> IO<Unit> = rust "crate::mark_right"
foreign finish : Unit -> IO<Unit> = rust "crate::finish"
let offset = 1i64
let rec walk (count : I64) (total : I64) =
  if count = 0 then total + offset else
    walk
      (let left = unsafe_perform_io (mark_left ()) in count - 1)
      (let right = unsafe_perform_io (mark_right ()) in total + count)
let sum = (check (walk 1000000 0) 500000500001i64 : Unit)
let main =
  let partial : I64 -> I64 = walk 2 in
  let first = (check (partial 0) 4i64 : Unit) in
  let second = (check (partial 1) 5i64 : Unit) in
  finish ()
"#,
    );
    let rust = fixture.emit().unwrap();
    assert!(rust.contains("continue;"));
    assert_no_allocations(
        &mut fixture,
        r#"
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
static PHASE: AtomicU32 = AtomicU32::new(0);

fn mark_left() { assert_eq!(PHASE.fetch_add(1, Relaxed) % 2, 0); }
fn mark_right() { assert_eq!(PHASE.fetch_add(1, Relaxed) % 2, 1); }
fn finish() { assert_eq!(PHASE.load(Relaxed), 2_000_008); }
"#,
    );
}

#[test]
fn deep_mutual_tail_recursion_uses_constant_stack_without_allocations() {
    let mut fixture = Fixture::new(
        r#"
open Core.IO
foreign pure macro check = rust "crate::check"
type Offset = { value: I32 }
let offset = { value = 7 }
let rec left (remaining, bonus) =
  if remaining = 0 then offset.value + bonus else right (remaining - 1)
and right (remaining : I32) =
  match remaining with
  | 0 -> offset.value + 2
  | n -> left (n - 1, 1)
let from_left = (check (left (1000000, 3)) 8 : Unit)
let from_right = (check (right 1000000) 9 : Unit)
let main = pure ()
"#,
    );
    assert_no_allocations(&mut fixture, "");
}

#[test]
fn local_partials_are_inline_and_evaluate_arguments_once_in_source_order() {
    let mut fixture = Fixture::new(
        r#"
open Core.IO
foreign pure macro check = rust "crate::check"
foreign begin : Unit -> IO<I32> = rust "crate::begin"
foreign supply : Unit -> IO<I32> = rust "crate::supply"
foreign between : Unit -> IO<Unit> = rust "crate::between"
foreign first_use : Unit -> IO<I32> = rust "crate::first_use"
foreign second_use : Unit -> IO<I32> = rust "crate::second_use"
let add first second third fourth = first + second + third + fourth
let rec repeat value n =
  if n = 0 then value else
    let next : I32 -> I32 = repeat value in next (n - 1)
let rec consume = fun once (value : I32) n ->
  if n = 0 then value else consume value (n - 1)
let main =
  let saved : I32 -> I32 -> I32 = add (unsafe_perform_io (begin ())) (unsafe_perform_io (supply ())) in
  let checkpoint = unsafe_perform_io (between ()) in
  let first = (check (saved (unsafe_perform_io (first_use ())) 1) 42 : Unit) in
  let second = (check (saved (unsafe_perform_io (second_use ())) 2) 46 : Unit) in
  let recursive : I32 -> I32 = repeat 42 in
  let consuming : FnOnce<I32, I32> = consume 42 in
  let repeated = (check (recursive 3 + recursive 5) 84 : Unit) in
  let consumed = (check (consuming 3) 42 : Unit) in
  pure ()
"#,
    );
    assert_no_allocations(
        &mut fixture,
        r#"
use std::sync::atomic::{AtomicU8, Ordering::Relaxed};
static PHASE: AtomicU8 = AtomicU8::new(0);

fn begin() -> i32 { assert_eq!(PHASE.fetch_add(1, Relaxed), 0); 10 }
fn supply() -> i32 { assert_eq!(PHASE.fetch_add(1, Relaxed), 1); 11 }
fn between() { assert_eq!(PHASE.fetch_add(1, Relaxed), 2); }
fn first_use() -> i32 { assert_eq!(PHASE.fetch_add(1, Relaxed), 3); 20 }
fn second_use() -> i32 { assert_eq!(PHASE.fetch_add(1, Relaxed), 4); 23 }
"#,
    );
}

#[test]
fn known_captureless_callbacks_use_concrete_types_without_allocating() {
    let mut fixture = Fixture::new(
        r#"
open Core.IO
open Core.Function (apply)
foreign pure macro check = rust "crate::check"
let inc n = n + 1
let dec = fun n -> n - 1
let twice callback value = callback (callback value)
let chain first second value = second (first value)
let run_once (callback : FnOnce<I32, I32>) = callback 40
let single = (check (apply inc 41) 42 : Unit)
let reused = (check (twice inc 40) 42 : Unit)
let distinct = (check (chain dec (fun n -> n * 2) 22) 42 : Unit)
let captured = let offset = 2i32 in (check (twice (fun n -> n + offset) 38) 42 : Unit)
let consumed = (check (run_once (fun once n -> n + 2)) 42 : Unit)
let main = pure ()
"#,
    );
    let rust = fixture.emit().unwrap();
    // The callback parameters use inferred Rust types, not boxed callable types.
    assert_eq!(rust.matches(": __arem::InlineCallback<_>|").count(), 6);
    assert_no_allocations(&mut fixture, "");
}

#[test]
fn captureless_functions_use_pointers_at_local_storage_and_known_returns() {
    let mut fixture = Fixture::new(
        r#"
open Core.IO
foreign pure macro check = rust "crate::check"
foreign select : Unit -> IO<Bool> = rust "crate::select"
foreign finish : Unit -> IO<Unit> = rust "crate::finish"
let inc (n : I32) = n + 1
let choose (up : Bool) : I32 -> I32 =
  match up with
  | true -> inc
  | false -> fun (n : I32) -> n - 1
let main =
  let stored : I32 -> I32 =
    if unsafe_perform_io (select ()) then (fun n -> n * 2) else inc in
  let first = (check (stored 21) 42 : Unit) in
  let reused = (check (stored 22) 44 : Unit) in
  let returned : I32 -> I32 = choose false in
  let second = (check (returned 43) 42 : Unit) in
  let direct = (check (choose true 41) 42 : Unit) in
  finish ()
"#,
    );
    let rust = fixture.emit().unwrap();
    assert!(rust.contains(": fn(i32) -> i32"));
    assert!(rust.contains("| -> fn(i32) -> i32"));
    assert!(!rust.contains("__arem::Function<'_, i32, i32>"));
    assert_no_allocations(
        &mut fixture,
        r#"
use std::sync::atomic::{AtomicU8, Ordering::Relaxed};
static SELECTIONS: AtomicU8 = AtomicU8::new(0);

fn select() -> bool { assert_eq!(SELECTIONS.fetch_add(1, Relaxed), 0); true }
fn finish() { assert_eq!(SELECTIONS.load(Relaxed), 1); }
"#,
    );
}

#[test]
fn a_capturing_function_return_retains_its_boxed_layout() {
    let mut fixture = Fixture::new(
        r#"
open Core.IO
foreign pure macro check = rust "crate::check"
let choose (offset : I32) : I32 -> I32 =
  if offset = 0 then (fun n -> n) else (fun n -> n + offset)
let main =
  let saved : I32 -> I32 = choose 2 in
  let result = (check (saved 40) 42 : Unit) in
  pure ()
"#,
    );
    let rust = fixture.emit().unwrap();
    assert!(rust.contains("__arem::Function<'_, i32, i32>"));
    assert_allocations(&mut fixture, 1, "");
}

#[test]
fn callbacks_stay_inline_when_forwarded_through_known_functions() {
    let mut fixture = Fixture::new(
        r#"
open Core.IO
foreign pure macro check = rust "crate::check"
let invoke value callback = callback value + callback (value + 1)
let middle value callback =
  let next = value + 1 in invoke next callback
let outer value callback = middle (value + 1) callback
let consume (callback : FnOnce<I32, I32>) = callback 40
let relay callback = consume callback
let result =
  let offset = 2i32 in (check (outer 17 (fun n -> n + offset)) 43 : Unit)
let consumed = (check (relay (fun once n -> n + 2)) 42 : Unit)
let main = pure ()
"#,
    );
    let rust = fixture.emit().unwrap();
    assert_eq!(rust.matches(": __arem::InlineCallback<_>|").count(), 5);
    // No callable on this fixture's forwarding path needs a boxed layout.
    assert!(!rust.contains("__arem::Function<'_, i32, i32>"));
    assert!(!rust.contains("__arem::Once<'_, i32, i32>"));
    assert_no_allocations(&mut fixture, "");
}

#[test]
fn immediately_run_io_binds_sequence_without_allocating() {
    let mut fixture = Fixture::new(
        r#"
open Core.IO
foreign pure macro check = rust "crate::check"
foreign first : Unit -> IO<I32> = rust "crate::first"
foreign second : Unit -> IO<I32> = rust "crate::second"
foreign finish : Unit -> IO<Unit> = rust "crate::finish"
let offset = 7i32
let result = unsafe_perform_io (
  let* a = first () in
  let* b = second () in
  let checked = (check (a + b + offset) 42 : Unit) in
  finish ())
let main = pure ()
"#,
    );
    let rust = fixture.emit().unwrap();
    assert_eq!(rust.matches("__arem::then_run(").count(), 2);
    assert!(!rust.contains("__arem::bind_run("));
    assert_no_allocations(
        &mut fixture,
        r#"
use std::sync::atomic::{AtomicU8, Ordering::Relaxed};
static PHASE: AtomicU8 = AtomicU8::new(0);

fn first() -> i32 { assert_eq!(PHASE.fetch_add(1, Relaxed), 0); 15 }
fn second() -> i32 { assert_eq!(PHASE.fetch_add(1, Relaxed), 1); 20 }
fn finish() { assert_eq!(PHASE.fetch_add(1, Relaxed), 2); }
"#,
    );
}

#[test]
fn stored_io_bind_allocates_only_its_outer_action_and_stays_deferred() {
    let mut fixture = Fixture::new(
        r#"
open Core.IO
foreign pure macro check = rust "crate::check"
foreign first : Unit -> IO<I32> = rust "crate::first"
foreign second : Unit -> IO<I32> = rust "crate::second"
foreign pending : Unit -> IO<Unit> = rust "crate::pending"
let offset = 7i32
let action =
  let* a = first () in
  let* b = second () in
  let checked = (check (a + b + offset) 42 : Unit) in
  pure ()
let before_run = unsafe_perform_io (pending ())
let main = action
"#,
    );
    assert_allocations(
        &mut fixture,
        1,
        r#"
use std::sync::atomic::{AtomicU8, Ordering::Relaxed};
static PHASE: AtomicU8 = AtomicU8::new(0);

fn pending() { assert_eq!(PHASE.fetch_add(1, Relaxed), 0); }
fn first() -> i32 { assert_eq!(PHASE.fetch_add(1, Relaxed), 1); 15 }
fn second() -> i32 { assert_eq!(PHASE.fetch_add(1, Relaxed), 2); 20 }
"#,
    );
}

#[test]
fn local_io_actions_stay_inline_and_run_only_when_consumed() {
    let mut fixture = Fixture::new(
        r#"
open Core.IO
foreign pure macro check = rust "crate::check"
foreign prepare : Unit -> IO<I32> = rust "crate::prepare"
foreign pending : Unit -> IO<Unit> = rust "crate::pending"
foreign first : Unit -> IO<I32> = rust "crate::first"
foreign second : Unit -> IO<I32> = rust "crate::second"
foreign between : Unit -> IO<Unit> = rust "crate::between"
foreign finish : Unit -> IO<Unit> = rust "crate::finish"
let main =
  let offset = 2i32 in
  let seed = pure (unsafe_perform_io (prepare ())) in
  let action =
    let* a = seed in
    let* b = first () in
    pure (a + b + offset)
  in
  let before_a = unsafe_perform_io (pending ()) in
  let result_a = (check (unsafe_perform_io action) 42 : Unit) in
  let thunk = defer (fun once _ ->
    let n = unsafe_perform_io (second ()) in n + offset) in
  let before_b = unsafe_perform_io (between ()) in
  let result_b = (check (unsafe_perform_io (let* n = thunk in pure n)) 42 : Unit) in
  finish ()
"#,
    );
    let rust = fixture.emit().unwrap();
    assert_eq!(rust.matches("__arem::bind_inline(").count(), 1);
    assert!(!rust.contains("__arem::bind_run("));
    assert_no_allocations(
        &mut fixture,
        r#"
use std::sync::atomic::{AtomicU8, Ordering::Relaxed};
static PHASE: AtomicU8 = AtomicU8::new(0);

fn prepare() -> i32 { assert_eq!(PHASE.fetch_add(1, Relaxed), 0); 10 }
fn pending() { assert_eq!(PHASE.fetch_add(1, Relaxed), 1); }
fn first() -> i32 { assert_eq!(PHASE.fetch_add(1, Relaxed), 2); 30 }
fn between() { assert_eq!(PHASE.fetch_add(1, Relaxed), 3); }
fn second() -> i32 { assert_eq!(PHASE.fetch_add(1, Relaxed), 4); 40 }
fn finish() { assert_eq!(PHASE.load(Relaxed), 5); }
"#,
    );
}

#[test]
fn an_escaping_local_io_action_keeps_the_boxed_layout() {
    let mut fixture = Fixture::new(
        r#"
open Core.IO
foreign pure macro check = rust "crate::check"
let make (value : I32) : IO<I32> =
  let action = pure value in action
let result = (check (unsafe_perform_io (make 42)) 42 : Unit)
let main = pure ()
"#,
    );
    assert_allocations(&mut fixture, 1, "");
}

#[test]
fn known_local_compositions_run_inner_first_without_allocating_or_boxing() {
    let mut fixture = Fixture::new(
        r#"
open Core.IO
open Core.Function (compose, compose_once)
foreign pure macro check = rust "crate::check"
foreign constructed : Unit -> IO<Unit> = rust "crate::constructed"
foreign inner_mark : Unit -> IO<Unit> = rust "crate::inner_mark"
foreign outer_mark : Unit -> IO<Unit> = rust "crate::outer_mark"
foreign finished : Unit -> IO<Unit> = rust "crate::finished"
let double n = n * 2
let main =
  let offset = 2i32 in
  let saved : I32 -> I32 =
    compose
      (fun n -> let event = unsafe_perform_io (outer_mark ()) in n + offset)
      (fun n -> let event = unsafe_perform_io (inner_mark ()) in n * 2) in
  let ready = unsafe_perform_io (constructed ()) in
  let first = (check (saved 20) 42 : Unit) in
  let second = (check (saved 21) 44 : Unit) in
  let consuming : FnOnce<I32, I32> =
    compose_once
      (fun once n -> let event = unsafe_perform_io (outer_mark ()) in n + offset)
      (fun once n -> let event = unsafe_perform_io (inner_mark ()) in n * 2) in
  let consumed = (check (consuming 20) 42 : Unit) in
  let direct = (check (compose (fun n -> n + offset) double 20) 42 : Unit) in
  finished ()
"#,
    );
    let rust = fixture.emit().unwrap();
    assert_eq!(rust.matches("__arem::compose(").count(), 2);
    assert_eq!(rust.matches("__arem::compose_once(").count(), 1);
    assert!(!rust.contains("__arem::Function<'_, i32, i32>"));
    assert!(!rust.contains("__arem::Once<'_, i32, i32>"));
    assert_no_allocations(
        &mut fixture,
        r#"
use std::sync::atomic::{AtomicU8, Ordering::Relaxed};
static PHASE: AtomicU8 = AtomicU8::new(0);

fn constructed() { assert_eq!(PHASE.fetch_add(1, Relaxed), 0); }
fn inner_mark() { assert_eq!(PHASE.fetch_add(1, Relaxed) % 2, 1); }
fn outer_mark() { assert_eq!(PHASE.fetch_add(1, Relaxed) % 2, 0); }
fn finished() { assert_eq!(PHASE.load(Relaxed), 7); }
"#,
    );
}

#[test]
fn tail_calls_keep_frames_with_drop_values() {
    let mut fixture = Fixture::new(
        r#"
open Core.IO
foreign type Token = rust "crate::Token"
foreign track : I32 -> IO<Token> = rust "crate::track"
foreign pure macro done = rust "crate::done"
let rec descend n =
  if n = 0 then () else
    let held = unsafe_perform_io (track n) in descend (n - 1)
let rec forward n =
  if n = 0 then () else
    let held = unsafe_perform_io (track n) in bounce (n - 1)
and bounce n = forward n
let rec accumulate n total =
  if n = 0 then total else
    let held = unsafe_perform_io (track n) in accumulate (n - 1) (total + 1)
let result = descend 3
let checked = (done : Unit)
let start : I32 -> Unit = if true then forward else bounce
let second = start 3
let checked_again = (done : Unit)
let third = accumulate 3 0
let checked_curried = (done : Unit)
let main = pure ()
"#,
    );
    let mut rust = fixture.emit().unwrap();
    rust.push_str(
        r#"
use std::sync::atomic::{AtomicI32, Ordering::Relaxed};
static NEXT_DROP: AtomicI32 = AtomicI32::new(1);

struct Token(i32);
impl Drop for Token {
    fn drop(&mut self) { assert_eq!(self.0, NEXT_DROP.fetch_add(1, Relaxed)); }
}

fn track(n: i32) -> Token { Token(n) }

#[macro_export]
macro_rules! done {
    () => { assert_eq!(NEXT_DROP.swap(1, Relaxed), 4) };
}
"#,
    );
    let output = Command::new(fixture.compile_rust(&rust)).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn assert_no_allocations(fixture: &mut Fixture, support: &str) {
    assert_allocations(fixture, 0, support);
}

fn assert_allocations(fixture: &mut Fixture, expected: usize, support: &str) {
    let mut rust = fixture
        .emit()
        .unwrap()
        .replacen("fn main() {", "fn arem_main() {", 1);
    rust.push_str(
        r#"
#[macro_export]
macro_rules! check {
    ($value:expr, $expected:expr) => { assert_eq!($value, $expected) };
}

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

struct CountingAllocator;
thread_local! {
    static ALLOCATIONS: Cell<usize> = const { Cell::new(0) };
}

unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.set(ALLOCATIONS.get() + 1);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        unsafe { System.dealloc(pointer, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

fn main() {
    std::thread::Builder::new().stack_size(64 * 1024).spawn(|| {
        let before = ALLOCATIONS.get();
        arem_main();
        assert_eq!(ALLOCATIONS.get() - before, EXPECTED_ALLOCATIONS);
    }).unwrap().join().unwrap();
}
"#,
    );
    rust.push_str(&format!(
        "const EXPECTED_ALLOCATIONS: usize = {expected};\n"
    ));
    rust.push_str(support);
    let output = Command::new(fixture.compile_rust(&rust)).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn recursive_curry_stages_run_before_the_next_argument_and_partials_remain_reusable() {
    let mut fixture = Fixture::new(
        r#"
open Core.IO
foreign type Token = rust "crate::Token"
foreign first : Unit -> IO<Token> = rust "crate::first"
foreign next : Unit -> IO<I32> = rust "crate::next"
foreign pure macro check = rust "crate::check"
let rec repeat (_ : Token) n =
  if n = 0 then 42 else repeat (unsafe_perform_io (first ())) (n - 1)
let rec borrowed n (_ : &Token) =
  if n = 0 then 42 else borrowed (n - 1) &(unsafe_perform_io (first ()))
let full = (check (repeat (unsafe_perform_io (first ())) (unsafe_perform_io (next ()))) : Unit)
let borrowed_full = (check (borrowed 0 &(unsafe_perform_io (first ()))) : Unit)
let after_borrow = unsafe_perform_io (next ())
let partial : I32 -> I32 = repeat (unsafe_perform_io (first ()))
let initial = (check (partial (unsafe_perform_io (next ()))) : Unit)
let again = (check (partial 0) : Unit)
let main = pure ()
"#,
    );
    let mut rust = fixture.emit().unwrap();
    rust.push_str(
        r#"
use std::sync::atomic::{AtomicU8, Ordering::Relaxed};
static STAGE: AtomicU8 = AtomicU8::new(0);

struct Token;
impl Drop for Token {
    fn drop(&mut self) { assert_eq!(STAGE.swap(2, Relaxed), 1); }
}

fn first() -> Token {
    assert_eq!(STAGE.swap(1, Relaxed), 0);
    Token
}

fn next() -> i32 {
    assert_eq!(STAGE.swap(0, Relaxed), 2);
    0
}

#[macro_export]
macro_rules! check {
    ($value:expr) => { assert_eq!($value, 42) };
}
"#,
    );
    let output = Command::new(fixture.compile_rust(&rust)).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn recursive_arithmetic_and_curried_partial_applications_execute() {
    Fixture::new(r#"
open Alloc.String (from)
open Core.IO
let rec factorial n = if n = 0 then 1 else n * factorial (n - 1)
let rec sum count total = if count = 0 then total else sum (count - 1) (total + count)
let partial : I32 -> I32 = sum 10
let main = if factorial 6 = 720 && partial 0 = 55 then print_line (String.from "recursive arithmetic") else pure ()
"#).stdout("recursive arithmetic\n");
}

#[test]
fn top_level_mutual_recursion_executes() {
    Fixture::new(
        r#"
open Alloc.String (from)
open Core.IO
let rec even n = if n = 0 then true else odd (n - 1)
and odd n = if n = 0 then false else even (n - 1)
let main =
  let* _ = print_line (if even 10 then (String.from "even") else (String.from "wrong")) in
  let* _ = print_line (if odd 9 then (String.from "odd") else (String.from "wrong")) in
  let* _ = print_line (if even 9 then (String.from "wrong") else (String.from "even")) in
  let* _ = print_line (if odd 8 then (String.from "wrong") else (String.from "odd")) in
  pure ()
"#,
    )
    .stdout("even\nodd\neven\nodd\n");
}

#[test]
fn local_mutual_recursion_executes() {
    Fixture::new(
        r#"
open Alloc.String (from)
open Core.IO
let parity n =
  let rec even m = if m = 0 then (String.from "even") else odd (m - 1)
  and odd m = if m = 0 then (String.from "odd") else even (m - 1)
  in even n
let main = let* _ = print_line (parity 4) in print_line (parity 3)
"#,
    )
    .stdout("even\nodd\n");
}

#[test]
fn local_mutual_recursion_captures_shared_definition_site_values() {
    // Two members that genuinely call each other and share the captured
    // `text`; each closure must keep its own definition-site value.
    Fixture::new(
        r#"
open Alloc.String (from)
open Core.IO
open Core.Clone
let make (text : &String) =
  let rec pick count = if count = 0 then clone text else skip count
  and skip count = pick (count - 1)
  in pick
let first_text = (String.from "first")
let second_text = (String.from "second")
let first : I32 -> String = make &first_text
let second : I32 -> String = make &second_text
let text = (String.from "wrong")
let main = let* _ = print_line (first 3) in print_line (second 3)
"#,
    )
    .stdout("first\nsecond\n");
}

#[test]
fn mutually_recursive_members_must_be_concrete() {
    // Inference succeeds (members are monomorphic but polymorphic), but
    // mutual members bypass the specialization path and cannot be lowered.
    let fixture = Fixture::new("let rec pair x y = (x, y)\nand use x = x");
    let error = fixture.emit().unwrap_err();
    assert!(
        error.contains("mutually recursive bindings must have concrete types"),
        "{error}"
    );
}

#[test]
fn recursive_function_literals_and_parameter_shadowing_work() {
    Fixture::new(
        r#"
open Alloc.String (from)
open Core.IO
let rec count = fun n -> if n = 0 then (String.from "literal") else count (n - 1)
let rec annotated = (fun n -> if n = 0 then (String.from "annotated") else annotated (n - 1) : I32 -> String)
let rec shadow shadow = shadow + 1
let main = let* _ = print_line (count 4) in
  let* _ = print_line (annotated 4) in
  if shadow 2 = 3 then print_line (String.from "parameter") else pure ()
"#,
    )
    .stdout("literal\nannotated\nparameter\n");
}

#[test]
fn local_recursive_functions_capture_definition_site_values() {
    Fixture::new(
        r#"
open Alloc.String (from)
open Core.IO
open Core.Clone
let make (text : &String) =
  let rec repeat count = if count = 0 then clone text else repeat (count - 1) in
  repeat
let first_text = (String.from "first")
let second_text = (String.from "second")
let first : I32 -> String = make &first_text
let second : I32 -> String = make &second_text
let text = (String.from "wrong")
let main = let* _ = print_line (first 3) in print_line (second 3)
"#,
    )
    .stdout("first\nsecond\n");
}

#[test]
fn recursive_names_keep_their_original_binding_after_shadowing() {
    Fixture::new(
        r#"
open Alloc.String (from)
open Core.IO
let rec render n = if n = 0 then (String.from "original") else render (n - 1)
let saved : I32 -> String = render
let render _ = (String.from "replacement")
let main = let* _ = print_line (saved 5) in print_line (render ())
"#,
    )
    .stdout("original\nreplacement\n");
}

#[test]
fn recursive_functions_specialize_at_multiple_concrete_types() {
    let mut fixture = Fixture::new(
        r#"
open Alloc.String (from)
open Core.IO
let rec repeat count value = if count = 0 then value else repeat (count - 1) value
let main = if repeat 3 42 = 42 && repeat 2 true then print_line (repeat 4 (String.from "polymorphic")) else pure ()
"#,
    );
    let code = fixture.emit().unwrap();
    assert_eq!(code.matches("fn __arem_recursive_").count(), 3);
    fixture.stdout("polymorphic\n");
}

#[test]
fn recursive_specializations_are_deduplicated_but_unused_definitions_are_not_lowered() {
    let source = r#"
open Alloc.String (from)
open Core.IO
let rec unused value = unused value
let rec repeat count = if count = 0 then (String.from "deduplicated") else repeat (count - 1)
let main = let* _ = print_line (repeat 2) in print_line (repeat 3)
"#;
    let mut fixture = Fixture::new(source);
    let code = fixture.emit().unwrap();
    assert_eq!(code.matches("fn __arem_recursive_").count(), 1);
    assert_eq!(code, Fixture::new(source).emit().unwrap());
    assert!(!code.contains("RefCell"));
    assert!(!code.contains("Rc::new_cyclic"));
    fixture.stdout("deduplicated\ndeduplicated\n");
}

#[test]
fn imported_recursive_functions_preserve_private_helpers_and_captured_values() {
    let mut fixture = Fixture::new(
        r#"
open Alloc.String (from)
open Core.IO
open Library (repeat)
let text = (String.from "wrong")
let main = let* _ = print_line (repeat 4) in print_line (Library.repeat 2)
"#,
    );
    fixture.write("Library.arem", "open Alloc.String (from)\nopen Core.Clone\nlet text = (String.from \"dependency\")\nlet helper value = clone &text\npub let rec repeat count = if count = 0 then helper () else repeat (count - 1)");
    assert_eq!(
        fixture
            .emit()
            .unwrap()
            .matches("fn __arem_recursive_")
            .count(),
        1
    );
    fixture.stdout("dependency\ndependency\n");
}

#[test]
fn higher_order_recursive_calls_and_captured_helpers_work() {
    Fixture::new(
        r#"
open Alloc.String (from)
open Core.IO
open Core.Clone
let invoke f x = f x
let make (text : &String) =
  let helper _ = clone text in
  let rec repeat count = if count = 0 then helper () else invoke repeat (count - 1) in
  repeat
let text = (String.from "higher order")
let main = print_line (make &text 6)
"#,
    )
    .stdout("higher order\n");
}

#[test]
fn recursion_captures_match_payloads_and_whole_value_bindings() {
    Fixture::new(
        r#"
open Alloc.String (from)
open Core.IO
open Core.Option
open Core.Clone
let make (option : &Option<String>) = match option with
| Some text -> (let rec repeat count = if count = 0 then clone text else repeat (count - 1) in repeat)
| None -> fun (_ : I32) -> (String.from "none")
let whole (option : &Option<String>) = match option with
| original -> (let rec repeat count = if count = 0 then (match original with | Some value -> Some (clone value) | None -> None) else repeat (count - 1) in repeat)
let payload = Some (String.from "payload")
let original = Some (String.from "whole")
let main = let* _ = print_line (make &payload 4) in
  print_line (Core.Option.unwrap_or (whole &original 4) (String.from "wrong"))
"#,
    )
    .stdout("payload\nwhole\n");
}

#[test]
fn nested_recursion_can_reference_an_enclosing_recursive_function() {
    Fixture::new(
        r#"
open Alloc.String (from)
open Core.IO
let rec outer n =
  let rec inner count = if count = 0 then 1 else outer (n - 1) + inner (count - 1) in
  if n = 0 then 1 else inner 2
let main = if outer 3 = 15 then print_line (String.from "nested recursion") else pure ()
"#,
    )
    .stdout("nested recursion\n");
}

#[test]
fn recursive_actions_defer_effects_and_can_be_rebuilt() {
    Fixture::new(
        r#"
open Alloc.String (from)
open Core.IO
let rec repeat count = if count = 0 then pure () else
  let* _ = print_line (String.from "step") in repeat (count - 1)
let action (_ : Unit) = repeat 2
let unused = repeat 5
let initialized = unsafe_perform_io (print_line (String.from "initialized"))
let main = let* _ = action () in action ()
"#,
    )
    .stdout("initialized\nstep\nstep\nstep\nstep\n");
}

#[test]
fn runtime_recursion_is_not_the_compile_time_specialization_limit() {
    Fixture::new(
        r#"
open Alloc.String (from)
open Core.IO
let rec descend count = if count = 0 then (String.from "finished") else descend (count - 1)
let main = print_line (descend 512)
"#,
    )
    .stdout("finished\n");
}

#[test]
fn recursive_nontermination_is_emitted_without_running_the_program() {
    let mut fixture =
        Fixture::new("open Core.IO\nlet rec loop value = loop value\nlet main = loop ()");
    // Compile only: running this program would intentionally diverge.
    fixture.compile();
}

#[test]
fn recursive_actions_return_rust_errors_as_values() {
    Fixture::new(
        r#"
open Alloc.String (from)
open Core.IO
open Core.Result
foreign type MissingEnv = rust "std::env::VarError"
foreign read_var : String -> IO<Result<String, MissingEnv>> = rust "std::env::var"
let rec descend count = if count = 0 then
  read_var (String.from "=")
  else descend (count - 1)
let main = let* result = descend 5 in match result with
  | Ok _ -> pure ()
  | Err _ -> print_line (String.from "received recursive error")
"#,
    )
    .stdout("received recursive error\n");
}

#[test]
fn recursive_initialization_is_strict_and_happens_before_main() {
    Fixture::new(r#"
open Alloc.String (from)
open Core.IO
let rec descend count = if count = 0 then unsafe_perform_io (print_line (String.from "initializer")) else descend (count - 1)
let main = print_line (String.from "main")
let strict = descend 3
"#).stdout("initializer\nmain\n");
    let output = Fixture::new("open Alloc.String (from)\nopen Core.IO\nlet rec fail count = if count = 0 then 1 / 0 else fail (count - 1)\nlet strict = fail 3\nlet main = print_line (String.from \"never\")").run();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("divide by zero"));
}

#[test]
fn recursive_example_compiles_and_runs() {
    Fixture::new(include_str!("../../../examples/Recursive.arem"))
        .stdout("Recursion works\nRecursion works\nRecursion works\n");
}

#[test]
fn asterisk_depth_sequences_nested_monads_and_preserves_errors() {
    Fixture::new(
        r#"
open Core.IO
open Core.Option (Option, Option (Some, None))
open Core.Result (Result, Result (Ok, Err))
foreign pure macro assert = rust "core::assert"

let mixed (first : IO<Result<Option<Result<I32, Bool>>, Str>>) : IO<Result<Option<Result<I32, Bool>>, Str>> =
  let**** value = first in pure (Ok (Some (Ok (value + 1))))

let main =
  let* a = mixed (pure (Err "outer")) in
  let* b = mixed (pure (Ok None)) in
  let* c = mixed (pure (Ok (Some (Err true)))) in
  let* d = mixed (pure (Ok (Some (Ok 41)))) in
  let* e =
    (let** _ = (pure (Err "skipped") : IO<Result<I32, Str>>) in
     let () = (assert false : Unit) in pure (Ok ())) in
  let f =
    let** value = (Some (Ok 42) : Option<Result<I32, Bool>>) in
    Some (Ok (value = 42)) in
  pure (match (a, b, c, d, e, f) with
    | (Err "outer", Ok None, Ok (Some (Err true)), Ok (Some (Ok 42)), Err "skipped", Some (Ok true)) -> ()
    | _ -> (assert false : Unit))
"#,
    )
    .stdout("");
}

#[test]
fn result_monad_specializes_generic_let_star_and_rejects_switching_errors() {
    Fixture::new(
        r#"
open Core.IO (pure)
open Core.Monad
open Core.Result (Result, Result (Ok, Err))
foreign pure macro assert = rust "core::assert"
let sequence<'m : Monad, 'a, 'b>
  (source : Monad.Action<'m, 'a>)
  (next : FnOnce<'a, Monad.Action<'m, 'b>>) =
  let* value = source in next value
let start : Monad.Action<Result<Unit, Str>, I32> = Monad.pure 42
let main =
  let finished : Monad.Action<Result<Unit, Str>, Bool> =
    sequence start (fun once value -> (Ok (value = 42) : Result<Bool, Str>)) in
  pure (match finished with | Ok true -> () | _ -> (assert false : Unit))
"#,
    )
    .stdout("");

    let error = Fixture::new(
        "open Core.Result (Result, Result (Ok, Err))\n\
         let invalid = let* _ = (Ok 42 : Result<I32, Str>) in (Err true : Result<Bool, Bool>)",
    )
    .emit()
    .unwrap_err();
    assert!(error.contains("type mismatch"), "{error}");
}

#[test]
fn implementation_headers_check_arity_declarations_and_specialization() {
    let body = "{ type Action<'b> = Box<'b>; let pure value = Box value; let bind (action : Box<'a>) = fun once (next : FnOnce<'a, Box<'b>>) -> match action with | Box value -> next value }";
    for (header, message) in [
        ("impl<'a> Monad for Box<'a>", None),
        ("impl Monad for Box", Some("expects 1 type argument")),
        ("impl Monad for Box<'a>", Some("undeclared type variable")),
        (
            "impl<'a> Monad for Box<'b>",
            Some("undeclared type variable"),
        ),
        (
            "impl Monad for Box<I32>",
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
        fs::write(&path, support::hosted_source(source).as_bytes()).unwrap();
        self.files.push(path);
    }

    fn emit(&self) -> Result<String, String> {
        let checked =
            check_file(&self.root.join("Main.arem"), None).map_err(|error| error.to_string())?;
        emit_rust_bin(&checked).map_err(|error| error.to_string())
    }

    fn compile(&mut self) -> PathBuf {
        let rust = self.emit().unwrap();
        self.compile_rust(&rust)
    }

    fn compile_rust(&mut self, rust: &str) -> PathBuf {
        self.write("generated.rs", rust);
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
fn executables_emit_bridges_only_for_used_foreign_methods() {
    let mut fixture = Fixture::new(
        "open Alloc.String (from)\nopen Core.IO\nopen Std.IO\nopen Core.Clone\nlet text = (String.from \"bridge\")\nlet main = let* _ = print_line (clone (&text)) in pure ()",
    );
    let rust = fixture.emit().unwrap();
    // The one used foreign method gets its bridge; the checked project's
    // other foreign implementations stay out of the executable.
    assert_eq!(rust.matches("fn __arem_bridge_").count(), 1);
    assert!(rust.contains("r#clone"));
    // Evidence and checks still validate every foreign implementation's
    // bounds and associated types, used or not.
    assert!(rust.contains("struct __AremEvidence"));
    assert!(rust.contains("fn __arem_check_bridge_"));
    fixture.stdout("bridge\n");
}

#[test]
fn executables_without_foreign_methods_emit_no_bridges() {
    let mut fixture = Fixture::new(
        "open Alloc.String (from)\nopen Core.IO\nopen Std.IO\nlet main = let* _ = print_line (String.from \"done\") in pure ()",
    );
    let rust = fixture.emit().unwrap();
    assert_eq!(rust.matches("fn __arem_bridge_").count(), 0);
    assert!(rust.contains("struct __AremEvidence"));
    assert!(rust.contains("fn __arem_check_bridge_"));
    fixture.stdout("done\n");
}

#[test]
fn hello_program_sequences_output() {
    Fixture::new(include_str!("../../../examples/Hello.arem")).stdout("Hello\nArem\n");
}

#[test]
fn construction_is_deferred_and_actions_can_be_rebuilt() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nlet unused = print_line (String.from \"never\")\nlet action (_ : Unit) = print_line (String.from \"again\")\nlet main = let* _ = action () in let* _ = action () in pure ()")
        .stdout("again\nagain\n");
}

#[test]
fn continuation_is_not_called_until_execution_and_bind_is_not_lexical() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nlet bind = 42\nlet main = let* value = pure (String.from \"later\") in let strict = print_line (String.from \"not run\") in print_line value")
        .stdout("later\n");
    Fixture::new("open Core.IO\nlet unused = let* _ = pure () in let bad = 1 / 0 in pure ()\nlet main = pure ()")
        .stdout("");
}

#[test]
fn polymorphic_higher_order_helpers_and_partial_applications_are_typed() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nlet id x = x\nlet apply (f : FnOnce<'a, 'b>) = fun once x -> f x\nlet choose a = fun once b -> a\nlet first : FnOnce<I32, String> = choose (String.from \"hello\")\nlet main = let number = id 42 in let truth = id true in print_line (apply first number)")
        .stdout("hello\n");
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nlet keep message = fun once n -> if n > 0 then message else (String.from \"empty\")\nlet saved : FnOnce<I32, String> = keep (String.from \"λ\")\nlet main = let* (f : FnOnce<I32, String>) = pure saved in print_line (f 2)")
        .stdout("λ\n");
}

#[test]
fn local_polymorphic_functions_and_reusable_captures() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nlet make message = let id x = x in let* _ = pure (id true) in print_line (id message)\nlet action (_ : Unit) = make (String.from \"shared\")\nlet main = bind (action ()) (fun once _ -> action ())")
        .stdout("shared\nshared\n");
}

#[test]
fn nested_functions_capture_definition_site_values_even_after_shadowing() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nopen Core.Clone\nlet text = (String.from \"original\")\nlet show _ = print_line (clone &text)\nlet text = (String.from \"shadowed\")\nlet make _ = let* _ = pure () in show ()\nlet action (_ : Unit) = make ()\nlet main = let* _ = action () in action ()")
        .stdout("original\noriginal\n");
}

#[test]
fn conditions_and_boolean_operators_short_circuit() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nlet main = if (false && 1 / 0 = 0) || true then print_line (String.from \"safe\") else let unused = 1 / 0 in pure ()")
        .stdout("safe\n");
}

#[test]
fn typed_let_bind_parameters_do_not_leak_into_action_scope() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nlet text = (String.from \"outer\")\nlet main = let* (text : String) = pure text in print_line text")
        .stdout("outer\n");
    let error = Fixture::new("open Core.IO\nlet main = let* x = pure x in print_line x")
        .emit()
        .unwrap_err();
    assert!(error.contains("unbound value `x`"), "{error}");
    let error = Fixture::new("open Core.IO\nlet main = let* (x : I32) = pure true in pure ()")
        .emit()
        .unwrap_err();
    assert!(error.contains("type mismatch"), "{error}");
}

#[test]
fn actions_do_not_run_before_strict_initialization_finishes() {
    let output =
        Fixture::new("open Alloc.String (from)\nopen Core.IO\nlet main = print_line (String.from \"never\")\nlet later = 1 / 0").run();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
}

#[test]
fn shared_dependency_initializers_are_emitted_once() {
    let mut fixture = Fixture::new(
        "open Left\nopen Right\nopen Core.IO\nlet main = let* _ = left () in right ()",
    );
    fixture.write("Left.arem", "open Shared\npub let left _ = action ()");
    fixture.write("Right.arem", "open Shared\npub let right _ = action ()");
    fixture.write(
        "Shared.arem",
        "open Alloc.String (from)\nopen Core.IO\nlet marker = 81234567\npub let action (_ : Unit) = print_line (String.from \"shared\")",
    );
    assert_eq!(fixture.emit().unwrap().matches("81234567_i32").count(), 1);
    fixture.stdout("shared\nshared\n");
}

#[test]
fn emission_is_deterministic_and_failed_lowering_creates_no_output() {
    let source = include_str!("../../../examples/Hello.arem");
    assert_eq!(
        Fixture::new(source).emit().unwrap(),
        Fixture::new(source).emit().unwrap()
    );
    let fixture = Fixture::new("open Core.IO\nlet value = pure (fun x -> x)\nlet main = pure ()");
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
    let mut fixture = Fixture::new(
        "open Alloc.String (from)\nopen Dependency\nopen Core.IO\nlet text = (String.from \"wrong\")\nlet main = show ()",
    );
    fixture.write(
        "Dependency.arem",
        "open Alloc.String (from)\nopen Core.IO\nopen Core.Clone\nlet text = (String.from \"right\")\npub let show _ = print_line (clone &text)",
    );
    fixture.stdout("right\n");
}

#[test]
fn unused_strict_initializers_are_not_discarded() {
    let output =
        Fixture::new("open Alloc.String (from)\nopen Core.IO\nlet unused = 1 / 0\nlet main = print_line (String.from \"never\")").run();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("divide by zero"));
}

#[test]
fn dependencies_initialize_before_importers_in_source_import_order() {
    let mut fixture = Fixture::new("open Z\nopen A\nopen Core.IO\nlet main = pure ()");
    fixture.write("Z.arem", "let fails_first = 1 / 0");
    fixture.write("A.arem", "let fails_second = 2147483647 + 1");
    let output = fixture.run();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("divide by zero"));
}

#[test]
fn invalid_actions_entrypoints_and_unimplemented_operators_are_diagnosed() {
    for (source, message) in [
        ("let helper x = x", "requires a main action"),
        (
            "open Core.IO\nlet main = let* x = 1 in pure ()",
            "type mismatch",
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
    let mut fixture = Fixture::new(
        "open Alloc.String (from)\nopen Core.IO\nlet main = print_line (String.from \"failure\")",
    );
    let executable = fixture.compile();
    let output = Command::new(executable)
        .stdout(fs::File::options().write(true).open("/dev/full").unwrap())
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("stdout write failed"));
}

#[test]
fn any_library_can_declare_rust_calls_returning_native_results() {
    let mut fixture = Fixture::new(
        "open Alloc.String (from)\nopen Core.IO\nopen Core.Result\nopen External\nlet main = let* result = read_var (String.from \"=\") in match result with | Ok _ -> print_line (String.from \"never\") | Err _ -> print_line (String.from \"handled\")",
    );
    fixture.write("External.arem", "open Core.IO\nopen Core.Result\npub foreign type MissingEnv = rust \"std::env::VarError\"\npub foreign read_var : String -> IO<Result<String, MissingEnv>> = rust \"std::env::var\"");
    fixture.stdout("handled\n");
}

#[test]
fn io_bind_does_not_short_circuit_an_err_value() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nopen Core.Result\nlet action : IO<Result<Unit, Bool>> = pure (Err true)\nlet main = let* _ = action in print_line (String.from \"continued\")").stdout("continued\n");
}

#[test]
fn unsafe_runner_is_ordinary_source_and_explicitly_executes_actions() {
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nlet eager = unsafe_perform_io (print_line (String.from \"explicit unsafe execution\"))\nlet main = print_line (String.from \"main\")")
        .stdout("explicit unsafe execution\nmain\n");
    let output =
        Fixture::new("open Core.IO\nlet main = defer (fun once _ -> let bad = 1 / 0 in ())").run();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("divide by zero"));
}

#[test]
fn opaque_wrappers_and_source_defined_monad_bind_need_no_core_privileges() {
    let mut fixture = Fixture::new(
        "open Alloc.String (from)\nopen Core.IO\nopen Boxed\nlet bind = 99\nlet result = let* text = wrap (String.from \"custom monad\") in wrap text\nlet main = print_line (unwrap result)",
    );
    fixture.write("Boxed.arem", "open Core.Monad\npub opaque type Box<'a> = Box of 'a\npub let wrap value = Box value\npub let unwrap value = match value with | Box payload -> payload\nlet pure value = wrap value\nlet bind (action : Box<'a>) = fun once (next : FnOnce<'a, Box<'b>>) -> next (unwrap action)\nimpl<'a> Monad for Box<'a> { type Action<'a> = Box<'a>; let pure value = pure value; let bind action = fun once (next : FnOnce<'a, Box<'b>>) -> bind action next }");
    fixture.stdout("custom monad\n");
}

#[test]
fn executable_calls_a_bounded_helper_with_explicit_concrete_monad_actions() {
    let mut fixture = Fixture::new(
        r#"
open Alloc.String (from)
open Core.IO
open Core.Monad
open Lift
type Wrap<'a> = Wrap of 'a
impl<'a> Monad for Wrap<'a> {
  type Action<'a> = Wrap<'a>;
  let pure value = Wrap value;
  let bind (action : Wrap<'a>) =
    fun once (next : FnOnce<'a, Wrap<'b>>) -> match action with | Wrap value -> next value
}
let wrapped : Monad.Action<Wrap<Unit>, String> = Lift.lift (String.from "wrapped")
let main =
  let* message = (Lift.sequence (pure (String.from "deferred")) (fun once text -> pure text)
                  : Monad.Action<IO<Unit>, String>) in
  match wrapped with | Wrap text ->
    let* _ = print_line text in print_line message
"#,
    );
    fixture.write(
        "Lift.arem",
        "open Core.Monad\n\
         pub let lift<'m: Monad, 'a> (value : 'a) : Monad.Action<'m, 'a> = Monad.pure value\n\
         pub let sequence (action : Monad.Action<'m, 'a>) \
         : FnOnce<FnOnce<'a, Monad.Action<'m, 'b>>, Monad.Action<'m, 'b>> = \
         fun once next -> let* value = action in next value",
    );
    fixture.stdout("wrapped\ndeferred\n");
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
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nopen Core.Result\nforeign type MissingEnv = rust \"std::env::VarError\"\nforeign read_var : String -> IO<Result<String, MissingEnv>> = rust \"std::env::var\"\nlet unused = read_var (String.from \"=\")\nlet main = pure ()")
        .stdout("");
    // String::len is a borrowed method and outside this initial bridge. A free
    // generic identity is a valid owned-argument function with no Result mapping.
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nforeign copy : String -> IO<String> = rust \"std::convert::identity\"\nlet main = let* text = copy (String.from \"owned\") in print_line text")
        .stdout("owned\n");
}

#[test]
fn executable_foreign_calls_carry_generic_native_values() {
    Fixture::new(
        r#"
open Alloc.String (from)
open Core.IO
foreign type Maybe<'a> = rust "core::option::Option"
foreign some : String -> IO<Maybe<String>> = rust "core::option::Option::Some"
foreign unwrap : Maybe<String> -> IO<String> = rust "core::option::Option::unwrap"
let main =
  let* value = some (String.from "native generic") in
  let* text = unwrap value in
  print_line text
"#,
    )
    .stdout("native generic\n");
}

#[test]
fn foreign_generic_headers_allow_lifetimes_and_type_parameters() {
    Fixture::new(
        "open Alloc.String (from)\nopen Core.IO\nopen Std.IO (print_line)\nforeign is_empty<lifetime 'a> : &'a String -> IO<Bool> = rust \"std::string::String::is_empty\"\nlet text = (String.from \"borrowed\")\nlet main = let* empty = is_empty (&text) in print_line (if empty then (String.from \"unexpected\") else (String.from \"lifetime header\"))",
    )
    .stdout("lifetime header\n");
    Fixture::new(
        "open Alloc.String (from)\nopen Core.IO\nopen Std.IO (print_line)\nforeign identity<'a> : 'a -> IO<'a> = rust \"core::convert::identity\"\nlet main = let* value = identity 42 in print_line (if value = 42 then (String.from \"type header\") else (String.from \"unexpected\"))",
    )
    .stdout("type header\n");
    // A missing header keeps the historical implicit-generalization behavior.
    Fixture::new(
        "open Alloc.String (from)\nopen Core.IO\nopen Std.IO (print_line)\nforeign identity : 'a -> IO<'a> = rust \"core::convert::identity\"\nlet main = let* value = identity 42 in print_line (if value = 42 then (String.from \"implicit\") else (String.from \"unexpected\"))",
    )
    .stdout("implicit\n");
}

#[test]
fn foreign_generic_headers_reject_unresolved_or_bounded_parameters() {
    for (source, message) in [
        (
            "foreign is_empty<lifetime 'a, 'b> : &'a String -> IO<Bool> = rust \"std::string::String::is_empty\"",
            "is not used in the foreign signature",
        ),
        (
            "foreign identity<'a> : 'b -> IO<'a> = rust \"core::convert::identity\"",
            "must be declared in the generic parameter list",
        ),
        (
            "foreign identity<'a: Copy> : 'a -> IO<'a> = rust \"core::convert::identity\"",
            "unknown trait bound `Copy`",
        ),
        (
            "foreign is_empty<lifetime 'long: 'short, lifetime 'short> : &'long String -> IO<Bool> = rust \"std::string::String::is_empty\"",
            "cannot have outlives bounds",
        ),
        (
            "pure foreign identity<'a> : 'a -> 'a = rust \"core::convert::identity\"",
            "pure foreign declarations cannot have generic parameters",
        ),
    ] {
        let source = format!("open Core.IO\n{source}\nlet main = pure ()");
        let fixture = Fixture::new(&source);
        let error = fixture.emit().unwrap_err();
        assert!(error.contains(message), "{source}\n{error}");
    }
}

#[test]
fn io_continuations_run_actions_before_local_owners_are_dropped() {
    Fixture::new(
        r#"
open Alloc.String (from)
open Core.IO
open Core.Option (Option (Some, None))
open Std.IO (print_line_or_panic)
foreign is_empty : &String -> IO<Bool> = rust "std::string::String::is_empty"

let check (text : String) =
  let* value = pure text in
  match Some value with
  | Some local ->
      let label = local in
      if true then is_empty (&label) else pure true
  | None -> pure true

let main =
  let* empty = check (String.from "borrowed") in
  print_line_or_panic (if empty then (String.from "unexpected") else (String.from "borrowed"))
"#,
    )
    .stdout("borrowed\n");
}

#[test]
fn file_write_errors_can_be_handled_without_panicking() {
    Fixture::new(include_str!("../../../examples/Recover.arem"))
        .stdout("Recovered from a file-write error\n");
    let mut fixture = Fixture::new("");
    let file = fixture.root.join("created.txt");
    fixture.files.push(file.clone());
    let source = format!(
        "open Core.IO\nopen Core.Result\nforeign write_file : Str -> Str -> IO<Result<Unit, IoError>> = rust \"std::fs::write\"\nlet main = let* result = write_file {:?} \"written by Rust\" in match result with | Ok _ -> pure () | Err _ -> print_line \"unexpected error\"",
        file.to_str().unwrap()
    );
    fixture.write("Main.arem", &source);
    fixture.stdout("");
    assert_eq!(fs::read_to_string(file).unwrap(), "written by Rust");
}

#[cfg(target_os = "linux")]
#[test]
fn stdout_errors_are_returned_without_panicking() {
    let mut fixture = Fixture::new(
        "open Alloc.String (from)\nopen Core.IO\nopen Std.IO\nopen Core.Result\nlet main = let* result = Std.IO.print_line (String.from \"failure\") in match result with | Err _ -> pure () | Ok _ -> defer (fun once _ -> let bad = 1 / 0 in ())",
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
            "open Core.IO\nforeign bad : I32 -> I32 = rust \"std::convert::identity\"\nlet main = pure ()",
            "must return",
        ),
        (
            "open Core.IO\nforeign bad : I32 -> IO<I32> = rust \"anything(); injected()\"\nlet main = pure ()",
            "Rust paths",
        ),
        (
            "open Core.IO\nforeign bad : I32 -> IO<I32> = rust \"anything\" throws I32\nlet main = pure ()",
            "expected",
        ),
        (
            "open Core.IO\nlet main = catch (pure ()) (fun error -> pure ())",
            "unbound value `catch`",
        ),
        (
            "open Core.IO\ntype Bad<'a> = Bad of 'b\nlet main = pure ()",
            "undeclared type variable",
        ),
        (
            "open Core.IO\ntype Bad<'a> = Bad of Bad<Bad<'a>>\nlet main = pure ()",
            "type-changing recursive arguments",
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
    let prefix = "open Core.IO\nopen Core.Monad\ntype Box<'a> = Box of 'a\n";
    for (implementation, message) in [
        (
            "impl<'a> Monad for Box<'a> { type Action<'a> = Box<'a>; let pure (value : I32) = Box value; let bind action next = match action with | Box value -> next value }",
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
            "impl<'a> Monad for Box<'a> { type Action<'a> = Box<I32>; let pure value = Box value; let bind action next = match action with | Box value -> next value }",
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
    let source = aremc::stdlib::find(&["Core".into(), "IO".into()])
        .unwrap()
        .source;
    assert!(source.contains("impl<'a> Monad for IO<'a> {"));
    assert!(!source.contains("IOMonad"));
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nlet main = if min (abs (-42)) 100 = 42 then print_line (String.from \"default prelude\") else pure ()")
        .stdout("default prelude\n");
    let error = Fixture::new("open Core.IO\nopen Core.Monad\ntype Marker = Marker\nimpl Monad for Marker { type Action<'a> = IO<'a>; let pure value = pure value; let bind action next = bind action next }\nlet main = pure ()").emit().unwrap_err();
    assert!(error.contains("not a separate marker"), "{error}");
}

#[test]
fn public_constructors_and_opaque_private_representations_compile() {
    let mut fixture = Fixture::new(
        "open Alloc.String (from)\nopen Core.IO\nopen Library\nlet text = match Box (String.from \"public constructor\") with | Box value -> value\nlet main = let* _ = print_line text in print_line (reveal (create (String.from \"hidden representation\")))",
    );
    fixture.write("Library.arem", "pub type Box<'a> = Box of 'a\ntype Hidden = Hidden of String\npub opaque type Public = Public of Hidden\npub let create text = Public (Hidden text)\npub let reveal value = match value with | Public hidden -> match hidden with | Hidden text -> text");
    fixture.stdout("public constructor\nhidden representation\n");
}
