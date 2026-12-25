//! Foreign-backed instance method tests.

use super::*;

const PROBE_LINKAGE: &[&str] = &[
    "--extern",
    "library=liblibrary.rlib",
    "--extern",
    "probe=libprobe.rlib",
    "-L",
    "dependency=.",
];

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
