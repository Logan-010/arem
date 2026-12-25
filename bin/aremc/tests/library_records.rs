use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
mod support;

static NEXT: AtomicU64 = AtomicU64::new(0);

struct Fixture {
    root: PathBuf,
}

impl Fixture {
    fn new(source: &str) -> Self {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/aremc-library-record-tests")
            .join(format!(
                "{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        fs::create_dir_all(&root).unwrap();
        let fixture = Self { root };
        fixture.write("Main.arem", source);
        fixture
    }

    fn write(&self, name: &str, source: &str) {
        fs::write(
            self.root.join(name),
            support::hosted_source(source).as_bytes(),
        )
        .unwrap();
    }

    fn emit(&self, no_std: bool) -> Result<String, aremc::project::ProjectError> {
        let checked = aremc::project::check_file(&self.root.join("Main.arem"), None)?;
        if no_std {
            aremc::codegen::emit_rust_no_std(&checked)
        } else {
            aremc::codegen::emit_rust(&checked)
        }
    }

    fn rustc(&self, source: &str, args: &[&str], output: &str) -> Output {
        Command::new("rustc")
            .current_dir(&self.root)
            .args(["--edition=2024", "-Dwarnings", source])
            .args(args)
            .args(["-o", output])
            .output()
            .unwrap()
    }

    fn library(&self, no_std: bool) -> String {
        let rust = self.emit(no_std).unwrap();
        assert_eq!(
            rust,
            self.emit(no_std).unwrap(),
            "emission must be deterministic"
        );
        self.write("generated.rs", &rust);
        succeeds(self.rustc(
            "generated.rs",
            &["--crate-type=rlib", "--crate-name=records"],
            "librecords.rlib",
        ));
        rust
    }

    fn consumer(&self, source: &str) -> Output {
        self.write("consumer.rs", source);
        self.rustc(
            "consumer.rs",
            &["--extern", "records=librecords.rlib"],
            "consumer",
        )
    }

    fn run(&self, source: &str, no_std: bool) {
        self.library(no_std);
        succeeds(self.consumer(source));
        succeeds(Command::new(self.root.join("consumer")).output().unwrap());
    }

    fn executable(&self, source: &str) -> Output {
        self.write("Main.arem", source);
        let checked = aremc::project::check_file(&self.root.join("Main.arem"), None).unwrap();
        self.write(
            "executable.rs",
            &aremc::executable::emit_rust_bin(&checked).unwrap(),
        );
        succeeds(self.rustc("executable.rs", &[], "executable"));
        Command::new(self.root.join("executable")).output().unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        // This uniquely created directory contains only this fixture's outputs.
        for entry in fs::read_dir(&self.root).unwrap() {
            let _ = fs::remove_file(entry.unwrap().path());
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
fn public_records_have_constructors_public_fields_and_first_order_functions() {
    let fixture = Fixture::new(
        "pub type Point = { hidden: I32; pub x: I32; pub y: I32 }\npub let create (x : I32) (y : I32) : Point = { y = y; hidden = 100; x = x }\npub let sum (point : Point) : I32 = point.x + point.y + point.hidden\npub let shift (point : Point) : Point = { point with x = 42 }",
    );
    fixture.run("fn main() { let point = records::Point::new(100, 20, 22); assert_eq!(point.x, 20); assert_eq!(records::sum(point), 142); let shifted = records::shift(records::create(1, 2)); assert_eq!(shifted.x, 42); assert_eq!(shifted.y, 2); }", false);
}

#[test]
fn opaque_records_keep_construction_private_but_expose_public_fields() {
    let fixture = Fixture::new(
        "pub opaque type Handle = { secret: String; pub age: U8 }\npub let create (_ : Unit) : Handle = { secret = \"hidden\"; age = 7u8 }\npub let reveal (handle : Handle) : String = handle.secret",
    );
    fixture.run("fn main() { let handle = records::create(()); assert_eq!(handle.age, 7); assert_eq!(records::reveal(handle), \"hidden\"); }", false);
    for source in [
        "fn main() { let _ = records::Handle::new(String::new(), 1); }",
        "fn main() { let handle = records::create(()); let _ = handle.secret; }",
        "fn main() { let _ = records::Handle { age: 1 }; }",
    ] {
        assert!(!fixture.consumer(source).status.success(), "{source}");
    }
}

#[test]
fn nonopaque_private_fields_are_constructor_arguments_not_public_rust_fields() {
    let fixture = Fixture::new(
        "pub type Packet = { hidden: String; pub count: I32 }\npub let hidden (packet : Packet) : String = packet.hidden",
    );
    fixture.run("fn main() { let packet = records::Packet::new(String::from(\"owned\"), 42); assert_eq!(packet.count, 42); assert_eq!(records::hidden(packet), \"owned\"); }", false);
    assert!(!fixture.consumer("fn main() { let packet = records::Packet::new(String::new(), 0); let _ = packet.hidden; }").status.success());
}

#[test]
fn no_std_nested_record_layouts_detect_alloc_without_string_expressions() {
    let fixture = Fixture::new(
        "type Inner = { pub text: String }\npub type Outer = { pub inner: Inner; pub count: I32 }\npub let identity (value : Outer) : Outer = value",
    );
    let rust = fixture.library(true);
    assert!(rust.contains("extern crate alloc;"));
    assert!(!rust.contains("std::"));
    fixture.write("portable_consumer.rs", "#![no_std]\npub fn round_trip(value: records::Outer) -> records::Outer { records::identity(value) }\n");
    succeeds(fixture.rustc(
        "portable_consumer.rs",
        &["--crate-type=rlib", "--extern", "records=librecords.rlib"],
        "libconsumer.rlib",
    ));
}

#[test]
fn no_std_scalar_records_do_not_need_alloc_and_empty_records_are_supported() {
    let fixture = Fixture::new(
        "unopen Core.Prelude\ntype Dead = { text: String }\npub type Empty = {}\npub type Point = { pub x: I32 }\npub let create (_ : Unit) : Empty = {}\npub let read (point : &Point) : &I32 = point.x",
    );
    let rust = fixture.library(true);
    assert!(!rust.contains("extern crate alloc;"));
    succeeds(fixture.consumer("fn main() { let _ = records::Empty::new(); let _ = records::create(()); let point = records::Point::new(42); assert_eq!(*records::read(&point), 42); assert_eq!(point.x, 42); }"));
    succeeds(
        Command::new(fixture.root.join("consumer"))
            .output()
            .unwrap(),
    );
}

#[test]
fn module_records_keep_nominal_identity_and_private_nested_layouts() {
    let fixture = Fixture::new(
        "open Left\nopen Right\npub type Pair = { pub left: Left.Item; pub right: Right.Item }\npub let create (value : I32) : Pair = { left = Left.create value; right = Right.create value }\npub let total (pair : Pair) : I32 = pair.left.value + pair.right.value",
    );
    fixture.write("Left.arem", "pub type Item = { pub value: I32 }\npub let create (value : I32) : Item = { value = value + 1 }");
    fixture.write("Right.arem", "pub type Item = { pub value: I32 }\npub let create (value : I32) : Item = { value = value + 10 }");
    fixture.run("fn main() { assert_eq!(records::total(records::create(2)), 15); let pair = records::create(3); assert_eq!(pair.left.value, 4); assert_eq!(pair.right.value, 13); }", true);
    assert!(
        !fixture
            .consumer("fn main() { let mut pair = records::create(3); pair.left = pair.right; }")
            .status
            .success()
    );
}

#[test]
fn record_updates_move_owned_fields_and_consuming_bases_even_if_fully_replaced() {
    let fixture = Fixture::new(
        "pub type Packet = { pub text: String; pub count: I32 }\npub let bump (packet : Packet) : Packet = { packet with count = 42 }",
    );
    fixture.run("fn main() { let packet = records::bump(records::Packet::new(String::from(\"kept\"), 0)); assert_eq!(packet.text, \"kept\"); assert_eq!(packet.count, 42); }", true);
    let invalid = Fixture::new(
        "pub type Point = { x: I32 }\npub let invalid (point : Point) : I32 = let updated = { point with x = 42 } in point.x + updated.x",
    );
    invalid.write("generated.rs", &invalid.emit(false).unwrap());
    let output = invalid.rustc("generated.rs", &["--crate-type=rlib"], "invalid.rlib");
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("moved"));
}

#[test]
fn field_identifiers_and_internal_marker_names_do_not_collide() {
    let fixture = Fixture::new(
        "pub type Data = { pub loop: I32; pub __arem_private: I32 }\npub let create (_ : Unit) : Data = { loop = 20; __arem_private = 22 }\npub let sum (value : Data) : I32 = value.loop + value.__arem_private",
    );
    fixture.run("fn main() { assert_eq!(records::sum(records::create(())), 42); assert_eq!(records::sum(records::Data::new(1, 2)), 3); }", false);
}

#[test]
fn explicit_record_lifetimes_preserve_borrows_and_reject_escape_in_rust() {
    let fixture = Fixture::new(
        r#"
pub type View<lifetime 'env, 'a> = { pub value: &'env 'a }

pub let view<lifetime 'env, 'a> (value : &'env 'a) : View<'env, 'a> =
  { value = value }

pub let read<lifetime 'env, 'a> (view : View<'env, 'a>) : &'env 'a =
  match view with | { value = value } -> value

pub let replace<lifetime 'env, 'a> (view : View<'env, 'a>) (value : &'env 'a)
  : View<'env, 'a> = { view with value = value }
"#,
    );
    fixture.run(
        r#"
fn main() {
    let original = String::from("borrowed");
    let replacement = String::from("replacement");
    let view: records::View<'_, String> = records::view(&original);
    assert!(core::ptr::eq(view.value, &original));
    assert!(core::ptr::eq(records::read(records::replace(view, &replacement)), &replacement));
    let number = 42;
    assert!(core::ptr::eq(records::View::new(&number).value, &number));
}
"#,
        true,
    );
    let output = fixture.consumer(
        r#"
fn escape<'a>() -> records::View<'a, String> {
    let local = String::from("too short");
    records::view(&local)
}

fn main() { let _ = escape(); }
"#,
    );
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("cannot return value referencing local variable"),
        "{stderr}"
    );
}

#[test]
fn function_outlives_bounds_are_preserved_and_enforced_in_rust() {
    let source = r#"
pub pure foreign trait Copy = rust "core::marker::Copy" {}

pub let shorten<lifetime 'long: 'short, lifetime 'short>
    (value : &'long I32) (_ : &'short I32) : &'short I32 =
  &( *value)

pub let forward<lifetime 'long: 'short, lifetime 'short>
    (value : &'long I32) (witness : &'short I32) : &'short I32 =
  shorten value witness

pub let attach<lifetime 'env, 'a: Copy + 'env>
    (value : &'env I32) (item : 'a) : &'env I32 * 'a =
  (value, item)
"#;
    let checked = aremc::check(source).unwrap();
    assert_eq!(
        checked.bindings[0].to_string(),
        "shorten : &'a I32 -> &'b I32 -> &'b I32 where 'a: 'b"
    );
    let fixture = Fixture::new(source);
    fixture.run(
        r#"
fn main() {
    let owner = 42;
    {
        let witness = 7;
        let shortened = records::forward(&owner, &witness);
        assert!(core::ptr::eq(shortened, &owner));
        let (value, item) = records::attach(&witness, &owner);
        assert_eq!((*value, *item), (7, 42));
    }
}
"#,
        true,
    );
    for (source, expected) in [
        (
            r#"
pub fn invalid<'long, 'short>(value: &'long i32, witness: &'short i32) -> &'short i32 {
    records::shorten(value, witness)
}
fn main() {}
"#,
            "'long: 'short",
        ),
        (
            r#"
pub fn invalid<'item, 'env>(value: &'env i32, item: &'item i32) -> (&'env i32, &'item i32) {
    records::attach(value, item)
}
fn main() {}
"#,
            "'item: 'env",
        ),
    ] {
        let output = fixture.consumer(source);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success());
        assert!(
            stderr.contains("lifetime may not live long enough"),
            "{stderr}"
        );
        assert!(stderr.contains(expected), "{stderr}");
    }
}

#[test]
fn generated_library_rejects_a_reborrow_with_the_wrong_outlives_direction() {
    let fixture = Fixture::new(
        "pub let invalid<lifetime 'long, lifetime 'short: 'long>\
         (value : &'long I32) (_ : &'short I32) : &'short I32 = &( *value)",
    );
    fixture.write("generated.rs", &fixture.emit(true).unwrap());
    let output = fixture.rustc("generated.rs", &["--crate-type=rlib"], "invalid.rlib");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(
        stderr.contains("lifetime may not live long enough"),
        "{stderr}"
    );
}

#[test]
fn library_partials_preserve_outlives_bounds_and_borrowed_captures() {
    let fixture = Fixture::new(
        r#"
let shorten<lifetime 'long: 'short, lifetime 'short>
    (value : &'long I32) (_ : &'short I32) : &'short I32 = &( *value)

pub let bind<lifetime 'long: 'short, lifetime 'short>
    (value : &'long I32) : &'short I32 -> &'short I32 = shorten value

pub type Entry<'a> = { pub number: I32; pub data: 'a }
let add<lifetime 'env, 'a: 'env>
    (entry : Entry<'a>) (witness : &'env I32) : I32 = entry.number + *witness
pub let bind_entry<lifetime 'env, 'a: 'env>
    (entry : Entry<'a>) : &'env I32 -> I32 = add entry
"#,
    );
    fixture.run(
        r#"
fn main() {
    let owner = 42;
    let witness = 1;
    let partial = records::bind(&owner);
    assert!(core::ptr::eq(partial(&witness), &owner));
    assert!(core::ptr::eq(partial(&witness), &owner));
    let entry = records::bind_entry(records::Entry::new(41, &owner));
    assert_eq!(entry(&witness), 42);
    assert_eq!(entry(&witness), 42);
}
"#,
        true,
    );
    let output = fixture.consumer(
        r#"
fn main() {
    let witness = 1;
    let partial = {
        let local = 42;
        records::bind(&local)
    };
    assert_eq!(*partial(&witness), 42);
}
"#,
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(
        stderr.contains("error[E0597]") && stderr.contains("local"),
        "{stderr}"
    );
}

#[test]
fn library_partials_reject_missing_outlives_bounds_even_when_the_body_does_not_need_them() {
    for source in [
        r#"
let add<lifetime 'long: 'short, lifetime 'short>
    (value : &'long I32) (witness : &'short I32) : I32 = *value + *witness
pub let invalid<lifetime 'long, lifetime 'short>
    (value : &'long I32) : &'short I32 -> I32 = add value
"#,
        r#"
let select<lifetime 'env, 'a: 'env> (item : 'a) (witness : &'env I32) : I32 = *witness
pub let invalid<lifetime 'env, 'a> (item : 'a) : &'env I32 -> I32 = select item
"#,
    ] {
        let fixture = Fixture::new(source);
        fixture.write("generated.rs", &fixture.emit(true).unwrap());
        let output = fixture.rustc("generated.rs", &["--crate-type=rlib"], "invalid.rlib");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success());
        assert!(
            stderr.contains("may not live long enough") && stderr.contains("Outlives"),
            "{stderr}"
        );
    }
}

#[test]
fn a_partial_only_callee_is_still_checked_at_its_original_bounds() {
    let fixture = Fixture::new(
        r#"
let invalid<lifetime 'long, lifetime 'short: 'long>
    (value : &'long I32) (_ : &'short I32) : &'short I32 = &( *value)
pub let bind<lifetime 'env> (value : &'env I32) : &'env I32 -> &'env I32 = invalid value
"#,
    );
    fixture.write("generated.rs", &fixture.emit(true).unwrap());
    let output = fixture.rustc("generated.rs", &["--crate-type=rlib"], "invalid.rlib");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(
        stderr.contains("lifetime may not live long enough"),
        "{stderr}"
    );
}

#[test]
fn executable_partials_preserve_borrowed_captures_and_reject_escapes() {
    let definitions = r#"
open Core.IO
let shorten<lifetime 'long: 'short, lifetime 'short>
    (value : &'long I32) (_ : &'short I32) : &'short I32 = &( *value)
"#;
    let fixture = Fixture::new("");
    let output = fixture.executable(&format!(
        r#"{definitions}
let main =
  let owner = 42i32 in
  let witness = 7i32 in
  let later = shorten (let marked = unsafe_perform_io (print_line "capture") in &owner) in
  let marked = unsafe_perform_io (print_line "constructed") in
  if *(later (&witness)) = owner && *(later (&witness)) = owner
  then print_line "borrowed partial" else pure ()
"#
    ));
    assert_eq!(output.stdout, b"capture\nconstructed\nborrowed partial\n");
    succeeds(output);

    fixture.write(
        "Main.arem",
        &format!(
            r#"{definitions}
let main =
  let witness = 7i32 in
  let later = let owner = 42i32 in shorten (&owner) in
  if *(later (&witness)) = 42i32 then pure () else pure ()
"#
        ),
    );
    let checked = aremc::project::check_file(&fixture.root.join("Main.arem"), None).unwrap();
    fixture.write(
        "executable.rs",
        &aremc::executable::emit_rust_bin(&checked).unwrap(),
    );
    let output = fixture.rustc("executable.rs", &[], "invalid");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(
        stderr.contains("error[E0597]") || stderr.contains("error[E0515]"),
        "{stderr}"
    );
}

#[test]
fn executable_outlives_specializations_keep_independent_lifetimes() {
    let fixture = Fixture::new("");
    let output = fixture.executable(
        r#"
open Core.IO
let offset = 40i32

let shorten<lifetime 'long: 'short, lifetime 'short>
    (value : &'long I32) (_ : &'short I32) : &'short I32 = &( *value)

let forward<lifetime 'long: 'short, lifetime 'short>
    (value : &'long I32) (witness : &'short I32) : &'short I32 =
  shorten value witness

let attach<lifetime 'env, 'a: 'env>
    (value : &'env I32) (item : 'a) : &'env I32 * 'a = (value, item)

let rec read<lifetime 'long: 'short, lifetime 'short>
    (value : &'long I32) (witness : &'short I32) (remaining : I32) : I32 =
  if remaining = 0i32 then offset + *(forward value witness)
  else read value witness (remaining - 1i32)

let main =
  let owner = 2i32 in
  let answer =
    let short = 7i32 in
    match attach (&short) (&owner) with
    | (witness, value) -> read value witness 2i32
  in
  if answer = 42i32 then print_line "bounded executable" else pure ()
"#,
    );
    assert_eq!(output.stdout, b"bounded executable\n");
    succeeds(output);
    let rust = fs::read_to_string(fixture.root.join("executable.rs")).unwrap();
    assert!(rust.contains("where 'bound0: 'bound1"));
}

#[test]
fn executable_outlives_specializations_bound_the_callable_environment() {
    // Runtime callables live for their environment region. A callable
    // whose signature mentions a shorter region is only valid while
    // that region outlives the environment.
    let fixture = Fixture::new("");
    let output = fixture.executable(
        r#"
open Core.IO
let capture<lifetime 'long: 'short, lifetime 'short>
    (value : &'long I32) (witness : &'short I32) : FnOnce<Unit, &'short I32> =
  fun once _ -> witness

let wrap<lifetime 'long: 'short, lifetime 'short>
    (value : &'long I32) (witness : &'short I32) : FnOnce<Unit, &'short I32> =
  fun once _ -> (capture value witness) ()

let main =
  let owner = 42i32 in
  let saved = capture (&owner) (&owner) in
  let nested = wrap (&owner) (&owner) in
  if *(saved ()) = owner && *(nested ()) = owner
  then print_line "bounded callables"
  else pure ()
"#,
    );
    assert_eq!(output.stdout, b"bounded callables\n");
    succeeds(output);
    let rust = fs::read_to_string(fixture.root.join("executable.rs")).unwrap();
    assert!(rust.contains("'bound0: 'env"));
}

#[test]
fn executable_outlives_specialization_rejects_invalid_bodies_and_calls() {
    for body in ["&( *value)", "shorten value witness"] {
        let fixture = Fixture::new(&format!(
            r#"
open Core.IO
let shorten<lifetime 'long: 'short, lifetime 'short>
    (value : &'long I32) (_ : &'short I32) : &'short I32 = &( *value)

let invalid<lifetime 'long, lifetime 'short: 'long>
    (value : &'long I32) (witness : &'short I32) : &'short I32 = {body}
let main =
  let owner = 42i32 in
  if *(invalid (&owner) (&owner)) = owner then pure () else pure ()
"#,
        ));
        let checked = aremc::project::check_file(&fixture.root.join("Main.arem"), None).unwrap();
        fixture.write(
            "executable.rs",
            &aremc::executable::emit_rust_bin(&checked).unwrap(),
        );
        let output = fixture.rustc("executable.rs", &[], "invalid");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success());
        assert!(
            stderr.contains("lifetime may not live long enough"),
            "{stderr}"
        );
    }
}

#[test]
fn borrowed_data_outlives_bounds_are_enforced_by_generated_rust() {
    let definitions = r#"
pub type View<lifetime 'owner: 'view, lifetime 'view, 'a: 'view> = {
  pub owner: &'owner I32; pub view: &'view I32; pub item: 'a
}
pub opaque type Saved<lifetime 'owner: 'view, lifetime 'view, 'a: 'view> =
  Hold of (&'owner I32 * &'view I32 * 'a)

pub let save<lifetime 'owner, lifetime 'view, 'a>
    (record : View<'owner, 'view, 'a>) : Saved<'owner, 'view, 'a> =
  Hold (record.owner, record.view, record.item)
pub let sum<lifetime 'owner, lifetime 'view, 'a> (saved : Saved<'owner, 'view, 'a>) =
  match saved with | Hold (owner, view, _) -> *owner + *view
"#;
    let fixture = Fixture::new(definitions);
    fixture.run(
        r#"
fn main() {
    let owner = 40;
    let view = 2;
    let item = String::from("borrowed");
    let data = records::View::new(&owner, &view, &item);
    assert_eq!(records::sum(records::save(data)), 42);
}
"#,
        true,
    );
    for (source, expected) in [
        (
            r#"
fn invalid<'owner, 'view>(owner: &'owner i32, view: &'view i32) -> i32 {
    let data: records::View<'owner, 'view, ()> = records::View::new(owner, view, ());
    *data.owner
}
fn main() {}
"#,
            "'owner: 'view",
        ),
        (
            r#"
fn invalid<'item, 'view>(item: &'item i32, view: &'view i32) -> i32 {
    let data: records::View<'view, 'view, &'item i32> = records::View::new(view, view, item);
    *data.item
}
fn main() {}
"#,
            "'item: 'view",
        ),
    ] {
        let output = fixture.consumer(source);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success());
        assert!(
            stderr.contains("lifetime may not live long enough"),
            "{stderr}"
        );
        assert!(stderr.contains(expected), "{stderr}");
    }

    let output = fixture.executable(&format!(
        r#"{definitions}
open Core.IO
let main =
  let owner = 40i32 in
  let view = 2i32 in
  let saved = save {{ owner = &owner; view = &view; item = () }} in
  if sum saved = 42i32 then print_line "outlives bounds" else pure ()
"#,
    ));
    assert_eq!(output.stdout, b"outlives bounds\n");
    succeeds(output);
    let rust = fs::read_to_string(fixture.root.join("executable.rs")).unwrap();
    assert!(rust.contains("where 'field0: 'field1, T2: 'field1"));
}

#[test]
fn malformed_data_outlives_bounds_are_diagnosed() {
    for (source, expected) in [
        (
            "type View<lifetime 'env: 'missing> = { value: &'env I32 }",
            "undeclared lifetime `'missing` in outlives bound",
        ),
        (
            "type View<lifetime 'env: 'a, 'a> = { value: &'env 'a }",
            "undeclared lifetime `'a` in outlives bound",
        ),
        (
            "type View<lifetime 'env, 'a: 'env + 'env> = View of 'a",
            "duplicate outlives bound `'env`",
        ),
    ] {
        let error = aremc::check(source).unwrap_err();
        assert!(error.message.contains(expected), "{error}");
    }
}

#[test]
fn explicit_variant_lifetimes_preserve_independent_borrows_and_reject_escapes() {
    let definitions = r#"
pub type Pair<lifetime 'left, lifetime 'right, 'a> =
  Both of (&'left 'a * &'right 'a) | First of &'left 'a

pub let pair<lifetime 'left, lifetime 'right, 'a>
    (left : &'left 'a) (right : &'right 'a) : Pair<'left, 'right, 'a> =
  Both (left, right)

pub let left<lifetime 'left, lifetime 'right, 'a>
    (value : Pair<'left, 'right, 'a>) : &'left 'a =
  match value with | Both (left, _) -> left | First left -> left
"#;
    let fixture = Fixture::new(definitions);
    fixture.run(
        r#"
fn main() {
    let owner = String::from("retained");
    let left = {
        let short = String::from("temporary");
        records::left(records::pair(&owner, &short))
    };
    assert!(core::ptr::eq(left, &owner));
    assert!(core::ptr::eq(records::left(records::Pair::First(&owner)), &owner));
}
"#,
        true,
    );
    let output = fixture.consumer(
        r#"
fn escape<'a>(other: &'a i32) -> records::Pair<'a, 'a, i32> {
    let local = 42;
    records::pair(other, &local)
}
fn main() { let _ = escape(&0); }
"#,
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(
        stderr.contains("error[E0515]") && stderr.contains("local"),
        "{stderr}"
    );

    let output = fixture.executable(&format!(
        r#"{definitions}
open Core.IO
let main =
  let owner = 42i32 in
  let retained = let short = 7i32 in left (pair (&owner) (&short)) in
  let first = left (First (&owner)) in
  if *retained = 42i32 && *first = 42i32 then print_line "borrowed variants" else pure ()
"#,
    ));
    assert_eq!(output.stdout, b"borrowed variants\n");
    succeeds(output);

    fixture.write(
        "Main.arem",
        &format!(
            r#"{definitions}
open Core.IO
let escape<lifetime 'env> (owner : I32) : Pair<'env, 'env, I32> = First (&owner)
let main =
  if *(left (escape 42i32)) = 42i32 then print_line "escaped" else pure ()
"#,
        ),
    );
    let checked = aremc::project::check_file(&fixture.root.join("Main.arem"), None).unwrap();
    fixture.write(
        "executable.rs",
        &aremc::executable::emit_rust_bin(&checked).unwrap(),
    );
    let output = fixture.rustc("executable.rs", &[], "invalid");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(stderr.contains("error[E0515]"), "{stderr}");
}

#[test]
fn stored_callable_environments_preserve_independent_borrows() {
    let fixture = Fixture::new(
        r#"
pub type Callbacks<lifetime 'left, lifetime 'right> = {
  pub repeat: Unit -> I32 + 'left;
  pub take: FnOnce<Unit, I32> + 'right
}

pub let build<lifetime 'left, lifetime 'right> (left : &'left I32) (right : &'right I32)
    : Callbacks<'left, 'right> =
  { repeat = fun _ -> *left; take = fun once _ -> *right }

pub let replace<lifetime 'left, lifetime 'right>
    (callbacks : Callbacks<'left, 'right>) (left : &'left I32) : Callbacks<'left, 'right> =
  { callbacks with repeat = fun _ -> *left }
"#,
    );
    fixture.run(
        r#"
fn main() {
    let left = 41;
    let repeat = {
        let right = 42;
        let callbacks: records::Callbacks<'_, '_> = records::build(&left, &right);
        assert_eq!((callbacks.take)(()), 42);
        callbacks.repeat
    };
    assert_eq!(repeat(()), 41);
    assert_eq!(repeat(()), 41);

    let right = 42;
    let left_ref = &left;
    let right_ref = &right;
    let callbacks = records::Callbacks::new(
        Box::new(move |()| *left_ref),
        Box::new(move |()| *right_ref),
    );
    assert_eq!((callbacks.repeat)(()), 41);
    let callbacks = records::replace(callbacks, &right);
    assert_eq!((callbacks.repeat)(()), 42);
    assert_eq!((callbacks.take)(()), 42);
}
"#,
        true,
    );
    for source in [
        r#"
fn escape<'a>() -> records::Callbacks<'a, 'a> {
    let local = 42;
    records::build(&local, &local)
}
fn main() { let _ = escape(); }
"#,
        r#"
fn main() {
    let left = 41;
    let take;
    {
        let right = 42;
        take = records::build(&left, &right).take;
    }
    assert_eq!(take(()), 42);
}
"#,
    ] {
        let output = fixture.consumer(source);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success());
        assert!(
            stderr.contains("error[E0515]") || stderr.contains("error[E0597]"),
            "{stderr}"
        );
    }
}

#[test]
fn unsupported_record_layouts_produce_source_diagnostics_not_rust_errors() {
    for (source, message) in [
        (
            "pub type Borrowed = { pub value: &String }",
            "borrowed record fields",
        ),
        (
            "pub type Borrowed = Borrowed of &String",
            "borrowed algebraic payloads require explicit lifetimes",
        ),
        (
            "pub type Callback = { pub function: I32 -> I32 -> I32 }",
            "callable record fields require a single-stage signature",
        ),
        (
            "pub type View<lifetime 'env> = { pub value: &'other I32 }",
            "undeclared lifetime `'other`",
        ),
        (
            "pub type View<lifetime 'env> = { pub value: &'env I32 }\npub let bad (value : View<I32>) = value",
            "expected a declared lifetime argument",
        ),
    ] {
        let fixture = Fixture::new(source);
        let error = fixture.emit(false).unwrap_err();
        assert!(error.path.ends_with("Main.arem"));
        assert!(error.diagnostic.message.contains(message), "{error}");
    }
}

#[test]
fn dead_dependency_record_layouts_are_pruned_but_public_records_are_roots() {
    let fixture = Fixture::new(
        "unopen Core.Prelude\nopen Library\npub let identity (value : I32) : I32 = value",
    );
    fixture.write(
        "Library.arem",
        "unopen Core.Prelude\npub type Callback = { pub function: I32 -> I32 }\npub type Text = { pub value: String }",
    );
    let rust = fixture.library(true);
    assert!(!rust.contains("__arem_records"));
    assert!(!rust.contains("extern crate alloc;"));
    let fixture = Fixture::new("pub type Text = { pub value: String }");
    let rust = fixture.library(true);
    assert!(rust.contains("extern crate alloc;"));
    succeeds(fixture.consumer("fn main() { assert_eq!(records::Text::new(String::from(\"exported\")).value, \"exported\"); }"));
}

#[test]
fn borrowed_string_fields_are_shared_references_without_cloning() {
    let fixture = Fixture::new(
        "pub type Text = { pub value: String }\npub let view (text : &Text) : &String = text.value",
    );
    fixture.run("fn main() { let text = records::Text::new(String::from(\"borrowed\")); let view = records::view(&text); assert!(core::ptr::eq(view, &text.value)); assert_eq!(text.value, \"borrowed\"); }", true);
}

#[test]
fn record_expressions_preserve_written_field_order_and_update_base_first() {
    let fixture = Fixture::new(
        "pub type Pair = { pub first: I32; pub second: I32 }\nlet divide (left : I32) (right : I32) : I32 = left / right\npub let create (_ : Unit) : Pair = { second = divide 1 0; first = divide (-2147483648i32) (-1) }\nlet base (_ : Unit) : Pair = { first = divide 1 0; second = 0 }\npub let update (_ : Unit) : Pair = { (base ()) with first = divide (-2147483648i32) (-1); second = 0 }",
    );
    fixture.run("fn main() { for call in [records::create, records::update] { let panic = std::panic::catch_unwind(|| call(())).err().expect(\"must trap\"); let message = panic.downcast_ref::<&str>().copied().or_else(|| panic.downcast_ref::<String>().map(String::as_str)).unwrap(); assert!(message.contains(\"divide by zero\"), \"{message}\"); } }", false);
}

#[test]
fn unsupported_live_dependency_layout_reports_its_original_field_location() {
    let fixture =
        Fixture::new("open Library\npub let extract (value : Library.Bad) : I32 = value.number");
    fixture.write(
        "Library.arem",
        "pub type Bad = { pub number: I32;\n pub function: I32 -> I32 -> I32 }",
    );
    let error = fixture.emit(true).unwrap_err();
    assert!(error.path.ends_with("Library.arem"));
    assert!(
        error
            .diagnostic
            .message
            .contains("callable record fields require a single-stage signature")
    );
    assert!(
        error.source.as_ref().unwrap()[error.diagnostic.span.start..].starts_with("pub function")
    );
}

#[test]
fn callable_record_fields_preserve_reuse_and_consumption_across_the_rust_boundary() {
    let fixture = Fixture::new(
        r#"
pub type Callbacks = {
  pub repeat: I32 -> I32;
  pub take: FnOnce<Unit, String>
}

pub type Read<'a> = { pub call: &'a -> I32 }

pub let reader (_ : Unit) : Read<I32> = { call = fun value -> *value }

pub let make (offset : I32) (text : String) : Callbacks =
  { repeat = fun value -> value + offset; take = fun once _ -> text }

pub let repeat_twice (callbacks : &Callbacks) (value : I32) =
  ( *callbacks.repeat) (( *callbacks.repeat) value)

pub let take (callbacks : Callbacks) = callbacks.take ()

pub let replace (callbacks : Callbacks) (offset : I32) : Callbacks =
  { callbacks with repeat = if offset = 0 then (fun value -> value) else (fun value -> value + offset) }

pub let take_by_match (callbacks : Callbacks) =
  match callbacks with | { take = action } -> action ()
"#,
    );
    let consumer = r#"
fn main() {
    let built = records::make(1, String::from("owned"));
    assert_eq!((built.repeat)(40), 41);
    assert_eq!((built.repeat)(41), 42);
    assert_eq!(records::repeat_twice(&built, 40), 42);
    let updated = records::replace(built, 2);
    assert_eq!((updated.repeat)(40), 42);
    assert_eq!((updated.take)(()), "owned");
    assert_eq!((updated.repeat)(20), 22);

    let external = String::from("from Rust");
    let built = records::Callbacks::new(Box::new(|value| value * 2), Box::new(move |()| external));
    assert_eq!(records::repeat_twice(&built, 10), 40);
    assert_eq!(records::take_by_match(built), "from Rust");
    assert_eq!(records::take(records::make(7, String::from("moved"))), "moved");

    let reader = records::Read::<i32>::new(Box::new(|value| *value));
    assert_eq!((reader.call)(&41), 41);
    assert_eq!((reader.call)(&42), 42);
    assert_eq!((records::reader(()).call)(&44), 44);
}
"#;
    fixture.run(consumer, true);
    fixture.run(consumer, false);
    let output = fixture.consumer(
        r#"
fn main() {
    let built = records::make(1, String::from("owned"));
    let _ = (built.take)(());
    let _ = (built.take)(());
}
"#,
    );
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("moved value"));
}

#[test]
fn stored_io_fields_remain_deferred_and_consuming_for_rust_consumers() {
    let fixture = Fixture::new(
        r#"
open Core.IO
open Core.Result

pub type Job<'a> = { pub action: IO<'a>; pub revision: I32 }

pub let make fail (numerator : I32) (divisor : I32) : Job<Result<I32, Bool>> =
  { action = if fail then pure (Err true)
             else defer (fun once _ -> Ok (numerator / divisor));
    revision = 0 }

pub let revise (job : Job<'a>) (revision : I32) : Job<'a> =
  { job with revision = revision }

let forward (action : IO<'a>) =
  let* result = action in pure result

pub let execute (job : Job<'a>) = forward job.action

pub let extract (job : Job<'a>) =
  match job with | { action = action } -> action
"#,
    );
    fixture.run(
        r#"
use records::__arem_io::{box_action, defer, unsafe_perform_io};
use std::{cell::Cell, rc::Rc};

fn main() {
    drop(records::make(false, 1, 0));
    let constructed = records::revise(records::make(false, 84, 2), 1);
    assert_eq!(constructed.revision, 1);
    let result: Result<i32, bool> = unsafe_perform_io(records::execute(constructed));
    assert_eq!(result, Ok(42));
    assert_eq!(unsafe_perform_io(records::extract(records::make(true, 1, 0))), Err(true));

    let calls = Rc::new(Cell::new(0));
    let make_job = || {
        let observed = Rc::clone(&calls);
        records::Job::new(box_action(defer(move |()| {
            observed.set(observed.get() + 1);
            Err::<i32, _>("failed")
        })), 0)
    };
    drop(make_job());
    assert_eq!(calls.get(), 0);
    let revised = records::revise(make_job(), 2);
    let action = records::extract(revised);
    assert_eq!(calls.get(), 0);
    assert_eq!(unsafe_perform_io(action), Err("failed"));
    assert_eq!(calls.get(), 1);
}
"#,
        true,
    );
    let output = fixture.consumer(
        r#"
use records::__arem_io::unsafe_perform_io;
fn main() {
    let job = records::make(false, 84, 2);
    let _ = unsafe_perform_io(job.action);
    let _ = unsafe_perform_io(job.action);
}
"#,
    );
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("moved value"));
}

#[test]
fn documented_record_library_example_runs_from_rust() {
    let fixture = Fixture::new(include_str!("../../../examples/RecordLibrary.arem"));
    fixture.run("fn main() { let point = records::Point::new(1, 2); assert_eq!(*records::x(&point), 1); let moved = records::with_x(point, 42); let label = records::label(String::from(\"answer\"), moved); assert_eq!(label.position.x, 42); assert_eq!(records::into_text(label), \"answer\"); }", true);
}

#[test]
fn library_matches_nested_records_guards_and_borrowed_strings() {
    let fixture = Fixture::new(
        "pub type Person = { pub name: String; pub age: I32 }\npub let classify (person : &Person) : I32 = match person with | { name = \"Ada\"; age = age } when *age > 18 -> 1 | { age = age } when *age > 18 -> 2 | {} -> 3\npub let take (person : Person) : String = match person with | { name = name } -> name",
    );
    fixture.run("fn main() { let person = records::Person::new(String::from(\"Ada\"), 42); assert_eq!(records::classify(&person), 1); assert_eq!(records::take(person), \"Ada\"); assert_eq!(records::classify(&records::Person::new(String::from(\"other\"), 42)), 2); }", true);
}

#[test]
fn public_algebraic_types_are_native_rust_enums_with_named_variants() {
    let fixture = Fixture::new(
        "pub type Choice = Empty | Text of String\npub let create (text : String) : Choice = Text text\npub let take (choice : Choice) : String = match choice with | Empty -> \"empty\" | Text text -> text\npub let empty (_ : Unit) : Choice = Empty",
    );
    fixture.run("fn main() { assert_eq!(records::take(records::Choice::Text(String::from(\"Rust\"))), \"Rust\"); assert_eq!(records::take(records::create(String::from(\"Arem\"))), \"Arem\"); assert!(matches!(records::empty(()), records::Choice::Empty)); }", true);
}

#[test]
fn opaque_algebraic_types_hide_their_representation_from_rust() {
    let fixture = Fixture::new(
        "pub opaque type Secret = Secret of String\npub let create (text : String) : Secret = Secret text\npub let take (secret : Secret) : String = match secret with | Secret text -> text",
    );
    fixture.run("fn main() { assert_eq!(records::take(records::create(String::from(\"hidden\"))), \"hidden\"); }", true);
    assert!(
        !fixture
            .consumer(
                "fn main() { let value = records::create(String::new()); let _ = value.__value; }"
            )
            .status
            .success()
    );
}

#[test]
fn generic_functions_and_records_preserve_type_parameters_and_owned_values() {
    let fixture = Fixture::new(
        "unopen Core.Prelude\npub type Pair<'a, 'b> = { pub first: 'a; pub second: 'b }\npub let identity value = value\npub let pair first second : Pair<'a, 'b> = { first = first; second = second }\npub let swap (pair : Pair<'a, 'b>) : Pair<'b, 'a> = { first = pair.second; second = pair.first }",
    );
    fixture.run("fn main() { assert!(records::identity(true)); assert_eq!(records::identity(String::from(\"owned\")), \"owned\"); let pair = records::swap(records::pair(String::from(\"first\"), 42)); assert_eq!(pair.first, 42); assert_eq!(pair.second, \"first\"); let _: records::Pair<bool, i32> = records::Pair::new(true, 42); }", true);
    assert!(!fixture.library(true).contains("extern crate alloc;"));
}

#[test]
fn generic_algebraic_constructors_and_matching_link_from_rust() {
    let fixture = Fixture::new(
        "pub type Maybe<'a> = Nothing | Just of 'a\npub let just value : Maybe<'a> = Just value\npub let nothing (_ : Unit) : Maybe<'a> = Nothing\npub let unwrap_or fallback (value : Maybe<'a>) : 'a = match value with | Nothing -> fallback | Just value -> value",
    );
    fixture.run("fn main() { assert_eq!(records::unwrap_or(0, records::just(42)), 42); assert_eq!(records::unwrap_or(String::from(\"fallback\"), records::nothing(())), \"fallback\"); let value = records::Maybe::Just(String::from(\"Rust\")); assert_eq!(records::unwrap_or(String::new(), value), \"Rust\"); }", true);
}

#[test]
fn generic_record_patterns_and_imported_generic_helpers_are_supported() {
    let fixture = Fixture::new(
        "open Library\npub type Box<'a> = { pub value: 'a }\npub let unbox (box : Box<'a>) : 'a = match box with | { value = value } -> Library.identity value",
    );
    fixture.write("Library.arem", "pub let identity value = value");
    fixture.run("fn main() { assert_eq!(records::unbox(records::Box::new(String::from(\"generic\"))), \"generic\"); assert!(records::unbox(records::Box::new(true))); }", true);
}

#[test]
fn unused_type_parameters_have_finite_phantom_layouts() {
    let fixture = Fixture::new(
        "pub type Token<'a> = {}\npub type State<'a> = Ready | Waiting\npub let token (_ : Unit) : Token<'a> = {}\npub let state (_ : Unit) : State<'a> = Ready",
    );
    fixture.run("fn main() { let _: records::Token<String> = records::token(()); let _: records::Token<bool> = records::Token::new(); let value: records::State<String> = records::state(()); assert!(matches!(value, records::State::Ready)); }", true);
}

#[test]
fn generic_functions_do_not_gain_implicit_copy_or_clone_bounds() {
    let fixture = Fixture::new(
        "pub type Pair<'a> = { pub first: 'a; pub second: 'a }\npub let duplicate value : Pair<'a> = { first = value; second = value }",
    );
    fixture.write("generated.rs", &fixture.emit(true).unwrap());
    let output = fixture.rustc("generated.rs", &["--crate-type=rlib"], "invalid.rlib");
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("moved"));
}

#[test]
fn nonexhaustive_library_matches_are_frontend_errors() {
    let fixture = Fixture::new(
        "pub type Choice = A | B\npub let take (value : Choice) : I32 = match value with | A -> 1",
    );
    assert!(
        fixture
            .emit(true)
            .unwrap_err()
            .diagnostic
            .message
            .contains("non-exhaustive")
    );
}

#[test]
fn recursive_generic_lists_compile_in_both_backends_without_cloning() {
    let source = "open Alloc.List\npub let build (_ : Unit) : List<String> = cons (\"first\", singleton \"second\")\npub let size (list : &List<'a>) : U64 = length list\npub let reversed (list : List<'a>) : List<'a> = reverse list\npub let first (list : List<String>) : String = match list with | Nil -> \"empty\" | Cons (head, _) -> head";
    let fixture = Fixture::new(source);
    fixture.run("fn main() { let list = records::build(()); assert_eq!(records::size(&list), 2); assert_eq!(records::first(records::reversed(list)), \"second\"); }", true);
    let executable = format!(
        "{source}\nopen Core.IO\nopen Std.IO\nlet main = print_line (first (reversed (build ())))"
    );
    fixture.write("Main.arem", &executable);
    let checked = aremc::project::check_file(&fixture.root.join("Main.arem"), None).unwrap();
    fixture.write(
        "executable.rs",
        &aremc::executable::emit_rust_bin(&checked).unwrap(),
    );
    succeeds(fixture.rustc("executable.rs", &[], "executable"));
    let output = Command::new(fixture.root.join("executable"))
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&output.stdout), "second\n");
    succeeds(output);
}

#[test]
fn regular_recursive_records_and_unary_variants_have_boxed_layouts() {
    let fixture = Fixture::new(
        "pub type Nat = Zero | Succ of Nat\npub let two (_ : Unit) : Nat = Succ (Succ Zero)\npub let rec count (value : &Nat) : U64 = match value with | Zero -> 0u64 | Succ tail -> 1u64 + count tail",
    );
    fixture.run("fn main() { assert_eq!(records::count(&records::two(())), 2); let value = records::Nat::Succ(Box::new(records::Nat::Zero)); assert_eq!(records::count(&value), 1); }", true);
    fixture.write("generated.rs", &fixture.emit(false).unwrap());
    fixture.write("included.rs", "mod generated { include!(\"generated.rs\"); } fn main() { assert_eq!(generated::count(&generated::two(())), 2); }");
    succeeds(fixture.rustc("included.rs", &[], "included"));
    let fixture = Fixture::new(
        "open Core.Option\npub type Link = { pub value: I32; pub next: Option<Link> }\npub let leaf (_ : Unit) : Link = { value = 42; next = None }\npub let extend (link : Link) : Link = { value = 1; next = Some link }\npub let rec size (link : &Link) : U64 = match link.next with | None -> 1u64 | Some next -> 1u64 + size next",
    );
    fixture.run(
        "fn main() { assert_eq!(records::size(&records::extend(records::leaf(()))), 2); let leaf = records::leaf(()); let value = records::Link::new(0, *leaf.next); assert_eq!(records::size(&value), 1); }",
        true,
    );
}

#[test]
fn nonregular_recursion_is_diagnosed() {
    let fixture = Fixture::new("type Bad<'a> = Bad of Bad<Bad<'a>>");
    assert!(
        fixture
            .emit(true)
            .unwrap_err()
            .diagnostic
            .message
            .contains("type-changing recursive arguments")
    );
}

#[test]
fn nested_patterns_across_boxed_recursive_edges_are_supported() {
    let fixture = Fixture::new(
        "pub type Nat = Zero | Succ of Nat\npub let nested (value : Nat) : I32 = match value with | Zero -> 0 | Succ Zero -> 1 | Succ _ -> 2",
    );
    fixture.run("fn main() { assert_eq!(records::nested(records::Nat::Zero), 0); assert_eq!(records::nested(records::Nat::Succ(Box::new(records::Nat::Zero))), 1); assert_eq!(records::nested(records::Nat::Succ(Box::new(records::Nat::Succ(Box::new(records::Nat::Zero))))), 2); }", true);
}

#[test]
fn recursive_record_layouts_and_projections_also_run_in_executables() {
    let fixture = Fixture::new(
        "open Core.Option\nopen Core.IO\nopen Std.IO\ntype Link = { value: I32; next: Option<Link> }\nlet leaf (_ : Unit) : Link = { value = 42; next = None }\nlet extend (link : Link) : Link = { value = 1; next = Some link }\nlet rec size (link : &Link) : U64 = match link.next with | None -> 1u64 | Some next -> 1u64 + size next\nlet main = if size &(extend (leaf ())) = 2u64 then print_line \"recursive record\" else pure ()",
    );
    let checked = aremc::project::check_file(&fixture.root.join("Main.arem"), None).unwrap();
    fixture.write(
        "executable.rs",
        &aremc::executable::emit_rust_bin(&checked).unwrap(),
    );
    succeeds(fixture.rustc("executable.rs", &[], "executable"));
    let output = Command::new(fixture.root.join("executable"))
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "recursive record\n"
    );
    succeeds(output);
}

#[test]
fn library_literal_patterns_include_borrowed_floats_characters_and_unit() {
    let fixture = Fixture::new(
        "pub let floating (value : &F64) : Bool = match value with | 1.5 -> true | _ -> false\npub let character (value : Char) : Bool = match value with | 'x' -> true | _ -> false\npub let unit (value : Unit) : I32 = match value with | () -> 42",
    );
    fixture.run("fn main() { assert!(records::floating(&1.5)); assert!(!records::floating(&f64::NAN)); assert!(records::character('x')); assert!(!records::character('y')); assert_eq!(records::unit(()), 42); }", true);
}

#[test]
fn generic_nary_products_have_native_rust_tuple_signatures() {
    let fixture = Fixture::new(
        "unopen Core.Prelude\npub let rotate (value : 'a * 'b * 'c) : 'b * 'c * 'a = match value with | (a, b, c) -> (b, c, a)\npub let nested (value : ('a * 'b) * 'c) : 'a * ('b * 'c) = match value with | ((a, b), c) -> (a, (b, c))",
    );
    fixture.run("fn main() { let value = records::rotate((String::from(\"owned\"), true, 42)); assert_eq!(value, (true, 42, String::from(\"owned\"))); assert_eq!(records::nested(((1, true), 'x')), (1, (true, 'x'))); }", true);
    assert!(!fixture.emit(true).unwrap().contains("extern crate alloc;"));
}

#[test]
fn borrowed_product_patterns_return_references_without_cloning() {
    let fixture = Fixture::new(
        "pub let split (pair : &('a * 'b)) : &'a * &'b = match pair with | (a, b) -> (a, b)",
    );
    fixture.run("fn main() { let pair = (String::from(\"borrowed\"), 42); let (a, b) = records::split(&pair); assert!(core::ptr::eq(a, &pair.0)); assert!(core::ptr::eq(b, &pair.1)); assert_eq!(pair.0, \"borrowed\"); }", true);
}

#[test]
fn product_fields_and_constructor_payloads_preserve_nested_shapes() {
    let fixture = Fixture::new(
        "pub type Packet<'a> = { pub value: 'a * Bool * I32 }\npub type Choice<'a> = Missing | Present of ('a * Bool) * I32\npub let packet (value : 'a) : Packet<'a> = { value = (value, true, 42) }\npub let choice (value : 'a) : Choice<'a> = Present ((value, true), 42)\npub let take (value : Choice<'a>) (fallback : 'a) : 'a = match value with | Missing -> fallback | Present ((value, _), _) -> value",
    );
    fixture.run("fn main() { let packet = records::packet(String::from(\"packet\")); assert_eq!(packet.value, (String::from(\"packet\"), true, 42)); assert_eq!(records::take(records::choice(String::from(\"choice\")), String::new()), \"choice\"); }", true);
}

#[test]
fn string_product_layouts_use_alloc_but_borrowed_layouts_are_diagnosed() {
    let fixture = Fixture::new(
        "pub type Packet = { pub value: String * Bool }\npub let create (_ : Unit) : Packet = { value = (\"allocated\", true) }",
    );
    assert!(fixture.library(true).contains("extern crate alloc;"));
    for source in [
        "pub type Borrowed = { pub value: I32 * &String }",
        "pub type Borrowed = Borrowed of I32 * &String",
    ] {
        let fixture = Fixture::new(source);
        assert!(
            fixture
                .emit(true)
                .unwrap_err()
                .diagnostic
                .message
                .contains("explicit lifetimes")
        );
    }
}

#[test]
fn recursive_product_patterns_support_nested_variants_and_guards() {
    let source = "open Alloc.List\nopen Core.Option\npub let build (_ : Unit) : List<Option<I32>> = Cons (Some 42, Cons (None, Nil))\npub let read (list : &List<Option<I32>>) : I32 = match list with | Cons (Some value, Cons (None, Nil)) when *value > 0 -> *value | _ -> 0";
    let fixture = Fixture::new(source);
    fixture.run("fn main() { let list = records::build(()); assert_eq!(records::read(&list), 42); assert_eq!(records::read(&list), 42); }", true);
    let output = fixture.executable(&format!("{source}\nopen Core.IO\nopen Std.IO\nlet main = if read &(build ()) = 42 then print_line \"nested product\" else pure ()"));
    assert_eq!(String::from_utf8_lossy(&output.stdout), "nested product\n");
    succeeds(output);
}

#[test]
fn failed_recursive_product_guards_do_not_move_strings_or_repeat_effects() {
    let source = "open Alloc.List\nopen Core.IO\nopen Std.IO\nlet reject (_ : Unit) : Bool = let ignored = unsafe_perform_io (print_line \"guard once\") in false\nlet take (list : List<String>) : String = match list with | Cons (head, _) when reject () -> head | Cons (head, _) -> head | Nil -> \"empty\"\nlet main = print_line (take (Cons (\"retained\", Nil)))";
    let fixture = Fixture::new(source);
    let output = fixture.executable(source);
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "guard once\nretained\n"
    );
    succeeds(output);
}

#[test]
fn tuple_elements_evaluate_once_in_written_order_and_capture_free_names() {
    let source = "open Core.IO\nopen Std.IO\nlet mark text = unsafe_perform_io (print_line text)\nlet values = (mark \"first\", mark \"second\", mark \"third\")\nlet make (text : String) = fun once (_ : Unit) -> (text, true)\nlet main = match make \"captured\" () with | (text, true) -> print_line text | (_, false) -> pure ()";
    let fixture = Fixture::new(source);
    let output = fixture.executable(source);
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "first\nsecond\nthird\ncaptured\n"
    );
    succeeds(output);
}

#[test]
fn owned_tuple_bindings_do_not_implicitly_clone_payloads() {
    let fixture = Fixture::new(
        "pub let invalid (value : String * Bool) : String * String = match value with | (text, _) -> (text, text)",
    );
    fixture.write("generated.rs", &fixture.emit(true).unwrap());
    let output = fixture.rustc("generated.rs", &["--crate-type=rlib"], "invalid.rlib");
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("moved"));
}

#[test]
fn borrowed_temporary_products_and_multiple_shared_reference_layers_work() {
    let source = "open Core.IO\nopen Std.IO\nlet read (value : &(String * I32)) : I32 = match value with | (_, number) -> *number\nlet nested (value : &(&(String * I32))) : I32 = match value with | (_, number) -> *number\nlet pair = (\"owned\", 42)\nlet reference = &pair\nlet main = if read &(\"temporary\", 42) = 42 && nested &reference = 42 then print_line \"borrowed products\" else pure ()";
    let fixture = Fixture::new(source);
    let output = fixture.executable(source);
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "borrowed products\n"
    );
    succeeds(output);
}

#[test]
fn documented_product_example_runs_in_the_native_backend() {
    let source = include_str!("../../../examples/Products.arem");
    let fixture = Fixture::new(source);
    let output = fixture.executable(source);
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "products\nsecond\n"
    );
    succeeds(output);
}

#[test]
fn tuples_of_io_actions_remain_deferred_and_sequence_without_cloning() {
    let source = "open Core.IO\nopen Std.IO\nlet actions = (print_line \"first action\", print_line \"second action\")\nlet initialized = unsafe_perform_io (print_line \"initialized\")\nlet main = match actions with | (first, second) -> let* _ = first in second";
    let fixture = Fixture::new(source);
    let output = fixture.executable(source);
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "initialized\nfirst action\nsecond action\n"
    );
    succeeds(output);
}

#[test]
fn generic_tree_library_example_has_a_real_rust_api_and_borrowed_traversal() {
    let fixture = Fixture::new(include_str!("../../../examples/DataLibrary.arem"));
    fixture.run("fn main() { let tree = records::branch(records::Pair::new(records::leaf(String::from(\"left\")), records::leaf(String::from(\"right\")))); assert_eq!(records::leaves(&tree), 2); assert_eq!(records::leftmost(tree), \"left\"); let pair = records::swap(records::Pair::new(true, 42)); assert_eq!(pair.left, 42); assert!(pair.right); }", true);
}

#[test]
fn recursive_coverage_terminates_when_a_later_record_field_is_uncovered() {
    let fixture = Fixture::new(
        "pub type Nat = More of Nat | Zero\npub type Product = { pub recursive: Nat; pub flag: Bool }\npub let incomplete (value : Product) : I32 = match value with | { recursive = _; flag = true } -> 1",
    );
    assert!(
        fixture
            .emit(true)
            .unwrap_err()
            .diagnostic
            .message
            .contains("non-exhaustive")
    );
    let fixture = Fixture::new(
        "pub type Nat = More of Nat | Zero\npub type Product = { pub recursive: Nat; pub flag: Bool }\npub let complete (value : Product) : I32 = match value with | { recursive = _; flag = true } -> 1 | { recursive = _; flag = false } -> 0",
    );
    fixture.run("fn main() { assert_eq!(records::complete(records::Product::new(records::Nat::Zero, false)), 0); }", true);
}

#[test]
fn generic_trait_obligations_are_not_silently_erased_from_library_contracts() {
    let fixture =
        Fixture::new("open Bounds\npub let identity<'a: Marker> (value : 'a) : 'a = value");
    fixture.write("Bounds.arem", "pub trait Marker {}\nimpl Marker for I32 {}");
    fixture.run(
        "fn main() { assert_eq!(records::identity(42i32), 42); }",
        true,
    );
    let output = fixture.consumer("fn main() { let _ = records::identity(true); }");
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("trait bound"));
}

#[test]
fn bundled_list_example_runs_as_a_native_executable() {
    let fixture = Fixture::new(include_str!("../../../examples/Lists.arem"));
    let checked = aremc::project::check_file(&fixture.root.join("Main.arem"), None).unwrap();
    fixture.write(
        "executable.rs",
        &aremc::executable::emit_rust_bin(&checked).unwrap(),
    );
    succeeds(fixture.rustc("executable.rs", &[], "executable"));
    let output = Command::new(fixture.root.join("executable"))
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&output.stdout), "second\n");
    succeeds(output);
}
