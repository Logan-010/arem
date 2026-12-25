//! Top-level initialization and instance state tests.

use super::*;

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
