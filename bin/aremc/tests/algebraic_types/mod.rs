//! Algebraic type layout and matching tests.

use super::*;

#[test]
fn public_algebraic_types_are_native_rust_enums_with_named_variants() {
    let fixture = Fixture::new(
        "open Alloc.String (from)\npub type Choice = Empty | Text of String\npub let create (text : String) : Choice = Text text\npub let take (choice : Choice) : String = match choice with | Empty -> (String.from \"empty\") | Text text -> text\npub let empty (_ : Unit) : Choice = Empty",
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
    let source = "open Alloc.String (from)\nopen Alloc.List\npub let build (_ : Unit) : List<String> = cons ((String.from \"first\"), singleton (String.from \"second\"))\npub let size (list : &List<'a>) : U64 = length list\npub let reversed (list : List<'a>) : List<'a> = reverse list\npub let first (list : List<String>) : String = match list with | Nil -> (String.from \"empty\") | Cons (head, _) -> head";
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
        "open Alloc.String (from)\nopen Core.Option\nopen Core.IO\nopen Std.IO\ntype Link = { value: I32; next: Option<Link> }\nlet leaf (_ : Unit) : Link = { value = 42; next = None }\nlet extend (link : Link) : Link = { value = 1; next = Some link }\nlet rec size (link : &Link) : U64 = match link.next with | None -> 1u64 | Some next -> 1u64 + size next\nlet main = if size &(extend (leaf ())) = 2u64 then print_line (String.from \"recursive record\") else pure ()",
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
