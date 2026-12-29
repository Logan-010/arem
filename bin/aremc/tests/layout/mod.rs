//! Basic record layout tests.

use super::*;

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
        "open Alloc.String (from)\npub opaque type Handle = { secret: String; pub age: U8 }\npub let create (_ : Unit) : Handle = { secret = (String.from \"hidden\"); age = 7u8 }\npub let reveal (handle : Handle) : String = handle.secret",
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
