use super::Type;

fn types(source: &str) -> Vec<String> {
    crate::check(source)
        .unwrap()
        .bindings
        .into_iter()
        .map(|binding| binding.ty.to_string())
        .collect()
}

fn rejects(source: &str, message: &str) {
    let error = crate::check(source).unwrap_err();
    assert!(error.message.contains(message), "{source}\n{error}");
    assert!(error.span.start <= error.span.end && error.span.end <= source.len());
}

#[test]
fn async_await_and_unit_bind_are_type_checked() {
    crate::check(
        "open Core.IO\nlet async delayed (x : I32) : I32 = x\nlet pending = async (await (delayed 42i32))\nlet action = let* _ = pure 42i32 in let* () = pure () in pure ()",
    )
    .unwrap();
    rejects(
        "let bad = await (async (()))",
        "only allowed inside an async body",
    );
    rejects("let bad = async (await (42i32))", "type mismatch");
    rejects(
        "open Core.IO\nlet bad = let* () = pure 42i32 in pure ()",
        "type mismatch",
    );
}

#[test]
fn nested_binds_require_the_requested_layers_and_keep_their_error_types() {
    rejects(
        "open Core.IO\nlet bad = let** x = pure 1i32 in pure x",
        "one known layer per star",
    );
    rejects(
        "open Core.IO\nopen Core.Result\nlet bad (action : IO<Result<I32, Str>>) = let** _ = action in pure (Err true)",
        "type mismatch",
    );
}

#[test]
fn literal_and_arithmetic_types() {
    assert_eq!(
        types("let a = 1 + 2 * 3\nlet b = true\nlet c = \"λ\"\nlet d = 'x'\nlet e = ()"),
        ["I32", "Bool", "Str", "Char", "Unit"]
    );
    assert_eq!(
        types("let compare x y = x <= y\nlet negative x = -x\nlet both a b = a && b"),
        [
            "'a -> 'b -> Bool",
            "'a -> Core.Ops.Neg.Output<'a>",
            "Bool -> Bool -> Bool"
        ]
    );
}

#[test]
fn literal_text_requires_an_explicit_owned_conversion() {
    rejects(
        "let text : String = \"literal\"",
        "cannot unify Str with String",
    );
    assert_eq!(
        types("open Alloc.String (from)\nlet text = String.from \"literal\""),
        ["String"]
    );
}

#[test]
fn polymorphic_identity_has_independent_instantiations() {
    assert_eq!(
        types("let id x = x\nlet a = id 1\nlet b = id true\nlet c = id \"text\""),
        ["'a -> 'a", "I32", "Bool", "Str"]
    );
}

#[test]
fn local_let_polymorphism_and_higher_order_functions() {
    assert_eq!(
        types("let x = let id x = x in let ignored = id true in id 1"),
        ["I32"]
    );
    assert_eq!(
        types("let compose f g x = f (g x)"),
        ["('a -> 'b) -> ('c -> 'a) -> 'c -> 'b"]
    );
}

#[test]
fn parameters_and_captured_variables_are_not_generalized() {
    rejects("let bad f = let a = f 1 in f true", "type mismatch");
    rejects(
        "let bad x = let f y = x in let a = f 1 + 1 in if f true then 1 else 2",
        "type mismatch",
    );
    assert_eq!(types("let keep x = let f y = x in f"), ["'a -> 'b -> 'a"]);
}

#[test]
fn occurs_check_rejects_self_application() {
    rejects("let bad x = x x", "infinite type");
    rejects("let rec bad x = bad (fun y -> x)", "infinite type");
}

#[test]
fn recursion_is_monomorphic_within_its_definition() {
    assert_eq!(
        types("let rec factorial n = if n = 0 then 1 else n * factorial (n - 1)"),
        ["I32 -> I32"]
    );
    assert_eq!(types("let rec loop = fun x -> loop x"), ["'a -> 'b"]);
    rejects(
        "let rec bad x = if true then bad 1 else bad true",
        "type mismatch",
    );
    rejects("let rec x = x", "recursive bindings must define functions");
}

#[test]
fn mutual_recursion_is_inferred_and_monomorphic() {
    assert_eq!(
        types(
            "let rec even n = if n = 0 then true else odd (n - 1)\n        and odd n = if n = 0 then false else even (n - 1)"
        ),
        ["I32 -> Bool", "I32 -> Bool"]
    );
    assert_eq!(
        types("let rec first x = second x\n        and second x = x + 1"),
        ["I32 -> I32", "I32 -> I32"]
    );
    // Each member generalizes against the outer environment only, so members
    // stay monomorphic, exactly like single recursive bindings. Later members
    // constrain earlier ones: using `pair` with the same argument twice unifies
    // its parameters.
    assert_eq!(
        types("let rec pair x y = (x, y)\n        and use x = pair x x"),
        ["'a -> 'a -> 'a * 'a", "'a -> 'a * 'a"]
    );
    rejects(
        "let rec bad x = if true then bad 1 else bad true",
        "type mismatch",
    );
    // The `rec` modifier is required for a chain joined by `and`.
    rejects(
        "let a x = b x\nand b x = x + 1",
        "binding chains joined by `and` require `let rec`",
    );
    rejects(
        "let rec a x = a x\nand a x = x + 1",
        "duplicate name `a` in a `let rec` chain",
    );
    // Recursive members must define functions, even in a chain.
    rejects(
        "let rec bad = 1\nand helper = 2",
        "recursive bindings must define functions",
    );
    // The group shares one local environment, so later members see earlier
    // members.
    assert_eq!(
        types("let rec helper x = x\n        and useit y = helper y"),
        ["'a -> 'a", "'a -> 'a"]
    );
}

#[test]
fn local_mutual_recursion_is_inferred_and_monomorphic() {
    assert_eq!(
        types(
            "let result = let rec even n = if n = 0 then true else odd (n - 1)\n                 and odd n = if n = 0 then false else even (n - 1)\n                 in even 10"
        ),
        ["Bool"]
    );
    rejects(
        "let result = let even n = odd (n - 1)\n                 and odd n = even (n - 1)\n                 in 0",
        "binding chains joined by `and` require `let rec`",
    );
}

#[test]
fn field_punning_is_inferred_and_constrained() {
    assert_eq!(
        types("type R = { x: I32 }\nlet x = 42\nlet record : R = { x }"),
        ["I32", "Standalone.R"]
    );
    assert_eq!(
        types(
            "type R = { name: Str; x: I32 }\nlet name = \"λ\"\nlet x = 42\nlet record : R = { name, x }"
        ),
        ["Str", "I32", "Standalone.R"]
    );
    rejects(
        "type R = { x: I32 }\nlet record : R = { missing }",
        "unknown record field `missing`",
    );
    rejects(
        "type R = { x: I32 }\nlet record : R = { x }",
        "unbound value `x`",
    );
    rejects(
        "type R = { x: Bool }\nlet x = 1\nlet record : R = { x }",
        "type mismatch",
    );
    rejects(
        "type R = { x: I32 }\nlet x = 1\nlet record : R = { x, missing }",
        "unknown record field `missing`",
    );
}

#[test]
fn field_punning_is_allowed_in_updates() {
    assert_eq!(
        types(
            "type Record<'a> = { name: Str; data: 'a }\nlet name = \"λ\"\nlet record : Record<I32> = { name = \"original\"; data = 42 }\nlet data = 43\nlet updated : Record<I32> = { record with data }"
        ),
        [
            "Str",
            "Standalone.Record<I32>",
            "I32",
            "Standalone.Record<I32>"
        ]
    );
    rejects(
        "type Record<'a> = { name: Str; data: 'a }\nlet record : Record<I32> = { name = \"a\"; data = 1 }\nlet updated : Record<I32> = { record with unknown }",
        "unknown record field `unknown`",
    );
}

#[test]
fn annotations_constrain_parameters_results_and_expressions() {
    assert_eq!(
        types("let id (x : 'a) : 'a = x\nlet add (x : I32) : I32 = x + 1\nlet a = (true : Bool)"),
        ["'a -> 'a", "I32 -> I32", "Bool"]
    );
    rejects("let f (x : I32) : Bool = x", "type mismatch");
    rejects("let x = (true : I32)", "type mismatch");
    rejects(
        "let f (x : 'a) (y : 'a) = if x then y + 1 else 0",
        "type mismatch",
    );
}

#[test]
fn annotation_variables_are_local_to_each_binding() {
    assert_eq!(
        types("let a (x : 'a) = x + 1\nlet b (x : 'a) = if x then 1 else 0"),
        ["I32 -> I32", "Bool -> I32"]
    );
}

#[test]
fn constructors_and_arity_are_checked() {
    rejects("let f (x : Missing) = x", "unknown type");
    rejects(
        "type IO<'a> = IO of (Unit -> 'a)\nlet f (x : IO) = x",
        "expects 1 type argument",
    );
    rejects("let f (x : I32<Bool>) = x", "expects 0 type argument");
    assert_eq!(
        types("type IO<'a> = IO of (Unit -> 'a)\nlet f (x : IO<IO<Unit>>) = x"),
        ["Standalone.IO<Standalone.IO<Unit>> -> Standalone.IO<Standalone.IO<Unit>>"]
    );
}

#[test]
fn function_type_annotations() {
    assert_eq!(
        types("let apply (f : I32 -> Bool) x = f x"),
        ["(I32 -> Bool) -> I32 -> Bool"]
    );
    rejects("let x : I32 -> Bool = fun x -> x + 1", "type mismatch");
}

#[test]
fn lexical_scopes_shadow_without_leaking() {
    assert_eq!(
        types("let x = 1\nlet y = let x = true in x\nlet z = x + 1\nlet x = x + 2"),
        ["I32", "Bool", "I32", "I32"]
    );
    rejects(
        "let x = let hidden = 1 in hidden\nlet y = hidden",
        "unbound value `hidden`",
    );
    rejects("let x = x", "unbound value `x`");
    rejects("let x = later\nlet later = 1", "unbound value `later`");
}

#[test]
fn duplicate_parameters_are_diagnosed_but_wildcards_can_repeat() {
    rejects("let f x x = x", "duplicate parameter");
    assert_eq!(types("let f _ _ = 1"), ["'a -> 'b -> I32"]);
}

#[test]
fn branches_conditions_calls_and_operators_are_checked() {
    rejects("let x = if 1 then 2 else 3", "type mismatch");
    rejects("let x = if true then 1 else false", "type mismatch");
    rejects("let x = 1 true", "type mismatch");
    rejects("let x = true + 1", "type mismatch");
    rejects("let x = 1 && true", "type mismatch");
    rejects("let equal f = (fun x -> x) = f", "function targets");
}

#[test]
fn main_is_an_io_unit_action_not_a_function_or_pure_result() {
    rejects("let main = 1", "type mismatch");
    rejects("let main x = x", "main must be an IO<Unit> action binding");
    // Divergence can inhabit any result type; this checks only its type,
    // not termination or the existence of a runtime.
    assert_eq!(
        types("let rec loop x = loop x\nlet main = loop ()"),
        ["'a -> 'b", "IO<Unit>"]
    );
}

#[test]
fn io_handles_cannot_be_unwrapped_by_pure_identity() {
    rejects(
        "type IO<'a> = IO of (Unit -> 'a)\nlet run (action : IO<I32>) : I32 = action",
        "type mismatch",
    );
    rejects("let x = unsafe_perform_io action", "unbound value");
}

#[test]
fn unsupported_imports_and_paths_are_explicit_errors() {
    rejects("open Module", "module loading");
    rejects("open rust Rayon.Prelude", "Rust imports");
    rejects("let x = Module.value", "unbound value `Module.value`");
    rejects("let f (x : Module.Value) = x", "unknown type");
}

#[test]
fn errors_point_to_the_offending_expression() {
    let source = "let x = 1 + true";
    let error = crate::check(source).unwrap_err();
    assert_eq!(&source[error.span.start..error.span.end], "1 + true");
}

#[test]
fn example_and_empty_library_modules_check_without_main() {
    assert_eq!(
        types(include_str!("../../../../examples/Math.arem")),
        ["'a -> 'b -> Core.Ops.Add.Output<'a, 'b>", "I32 -> I32"]
    );
    assert!(crate::check("").unwrap().bindings.is_empty());
}

#[test]
fn displayed_type_variables_are_canonical_not_allocation_ids() {
    let ty = Type::function(
        Type::Variable(99),
        Type::function(Type::Variable(3), Type::Variable(99)),
    );
    assert_eq!(ty.to_string(), "'a -> 'b -> 'a");
}

#[test]
fn in_memory_check_uses_the_same_implicit_prelude_and_opt_out() {
    assert_eq!(types("let answer = min (abs (-42)) 100"), ["I32"]);
    rejects(
        "unopen Core.Prelude\nlet answer = min 1 2",
        "unbound value `min`",
    );
    assert_eq!(
        types("unopen Core.Prelude\nopen Core.Cmp\nlet answer = min 1 2"),
        ["I32"]
    );
}

#[test]
fn foreign_macros_are_annotated_strict_bridges() {
    assert_eq!(
        types(
            "foreign pure macro join = rust \"core::concat\"\nlet x = (join \"a\" \"b\" : String)"
        ),
        ["String"]
    );
    assert_eq!(
        types(
            "unopen Core.Prelude\nforeign macro act = rust \"core::concat\"\nlet a = unsafe (act \"x\" : Str)"
        ),
        ["IO<Str>"]
    );
    assert_eq!(types("let value = unsafe (42i32)"), ["I32"]);
    rejects(
        "foreign pure macro join = rust \"core::concat\"\nlet x = join \"a\" \"b\"",
        "foreign macro invocations require an explicit type annotation",
    );
    rejects(
        "foreign pure macro join = rust \"core::concat\"\nlet f = join",
        "foreign macro invocations require an explicit type annotation",
    );
    rejects(
        "foreign pure macro join = rust \"core::concat\"\nlet x : String = join \"a\" \"b\"",
        "foreign macro invocations require an explicit type annotation",
    );
    rejects(
        "foreign pure macro join = rust \"core::concat\"\nforeign macro join = rust \"core::concat\"",
        "duplicate foreign macro `join`",
    );
    rejects(
        "let join = 1\nforeign pure macro join = rust \"core::concat\"",
        "shadows a name already in scope",
    );
    rejects(
        "open Core.IO\nforeign pure macro act = rust \"core::concat\"\nlet a = (act \"x\" : IO<Unit>)",
        "pure foreign macros must not produce a Core.IO.IO action",
    );
}

#[test]
fn environment_substitutions_prevent_overgeneralization() {
    rejects(
        "let bad x = let y z = x z in let a = y 1 in y true",
        "type mismatch",
    );
    rejects(
        "let bad f = let x = f () in let a = x 1 in x true",
        "type mismatch",
    );
}
#[test]
fn tests_are_private_named_unit_or_unit_action_bodies() {
    assert_eq!(
        types(
            "let earlier = 1\ntest earlier = if earlier = 1 then () else ()\nlet later = earlier"
        ),
        ["I32", "I32"],
    );
    rejects("test same = ()\ntest same = ()", "duplicate test `same`");
    rejects(
        "test unfinished = true",
        "test body must return Unit or IO<Unit>",
    );
    rejects(
        "open Core.IO\ntest unfinished = pure true",
        "test body must return Unit or IO<Unit>",
    );
    rejects(
        "test helper = ()\nlet result = helper",
        "unbound value `helper`",
    );
    rejects(
        "test ordered = later\nlet later = ()",
        "unbound value `later`",
    );
}
