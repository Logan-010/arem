//! Record field layout and consumer tests.

use super::*;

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
fn field_punning_resolves_to_the_same_named_value() {
    let fixture = Fixture::new(
        "pub type Pair = { pub first: I32; pub second: I32 }\n\
         pub let base (_ : Unit) : Pair = { first = 21i32; second = 22i32 }\n\
         pub let punned (_ : Unit) : Pair = let first = 10i32 in let second = 20i32 in { first, second }\n\
         pub let updated (_ : Unit) : Pair = let second = 42i32 in { (base ()) with second }",
    );
    fixture.run(
        "fn main() { \
         let punned = records::punned(()); assert_eq!(punned.first, 10); assert_eq!(punned.second, 20); \
         let updated = records::updated(()); assert_eq!(updated.first, 21); assert_eq!(updated.second, 42); }",
        false,
    );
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
    let fixture = Fixture::new(include_str!("../../../../examples/RecordLibrary.arem"));
    fixture.run("fn main() { let point = records::Point::new(1, 2); assert_eq!(*records::x(&point), 1); let moved = records::with_x(point, 42); let label = records::label(String::from(\"answer\"), moved); assert_eq!(label.position.x, 42); assert_eq!(records::into_text(label), \"answer\"); }", true);
}

#[test]
fn library_matches_nested_records_guards_and_borrowed_strings() {
    let fixture = Fixture::new(
        "pub type Person = { pub name: String; pub age: I32 }\npub let classify (person : &Person) : I32 = match person with | { name = \"Ada\"; age = age } when *age > 18 -> 1 | { age = age } when *age > 18 -> 2 | {} -> 3\npub let take (person : Person) : String = match person with | { name = name } -> name",
    );
    fixture.run("fn main() { let person = records::Person::new(String::from(\"Ada\"), 42); assert_eq!(records::classify(&person), 1); assert_eq!(records::take(person), \"Ada\"); assert_eq!(records::classify(&records::Person::new(String::from(\"other\"), 42)), 2); }", true);
}
