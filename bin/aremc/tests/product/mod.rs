//! Product type layout and behavior tests.

use super::*;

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
        "open Alloc.String (from)\npub type Packet = { pub value: String * Bool }\npub let create (_ : Unit) : Packet = { value = ((String.from \"allocated\"), true) }",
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
    let output = fixture.executable(&format!("{source}\nopen Core.IO\nopen Std.IO (print_line)\nlet main = if read &(build ()) = 42 then print_line \"nested product\" else pure ()"));
    assert_eq!(String::from_utf8_lossy(&output.stdout), "nested product\n");
    succeeds(output);
}

#[test]
fn failed_recursive_product_guards_do_not_move_strings_or_repeat_effects() {
    let source = "open Alloc.String (from)\nopen Alloc.List\nopen Core.IO\nopen Std.IO\nlet reject (_ : Unit) : Bool = let ignored = unsafe_perform_io (print_line (String.from \"guard once\")) in false\nlet take (list : List<String>) : String = match list with | Cons (head, _) when reject () -> head | Cons (head, _) -> head | Nil -> (String.from \"empty\")\nlet main = print_line (take (Cons ((String.from \"retained\"), Nil)))";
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
    let source = "open Alloc.String (from)\nopen Core.IO\nopen Std.IO\nlet mark text = unsafe_perform_io (print_line text)\nlet values = (mark (String.from \"first\"), mark (String.from \"second\"), mark (String.from \"third\"))\nlet make (text : String) = fun once (_ : Unit) -> (text, true)\nlet main = match make (String.from \"captured\") () with | (text, true) -> print_line text | (_, false) -> pure ()";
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
    let source = "open Alloc.String (from)\nopen Core.IO\nopen Std.IO\nlet read (value : &(String * I32)) : I32 = match value with | (_, number) -> *number\nlet nested (value : &(&(String * I32))) : I32 = match value with | (_, number) -> *number\nlet pair = ((String.from \"owned\"), 42)\nlet reference = &pair\nlet main = if read &((String.from \"temporary\"), 42) = 42 && nested &reference = 42 then print_line (String.from \"borrowed products\") else pure ()";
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
    let source = include_str!("../../../../examples/Products.arem");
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
    let source = "open Alloc.String (from)\nopen Core.IO\nopen Std.IO\nlet actions = (print_line (String.from \"first action\"), print_line (String.from \"second action\"))\nlet initialized = unsafe_perform_io (print_line (String.from \"initialized\"))\nlet main = match actions with | (first, second) -> let* _ = first in second";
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
    let fixture = Fixture::new(include_str!("../../../../examples/DataLibrary.arem"));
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
    let fixture = Fixture::new(include_str!("../../../../examples/Lists.arem"));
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
