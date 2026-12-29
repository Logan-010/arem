//! Record and variant lifetime bound tests.

use super::*;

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
open Alloc.String (from)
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
  if answer = 42i32 then print_line (String.from "bounded executable") else pure ()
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
open Alloc.String (from)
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
  then print_line (String.from "bounded callables")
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
