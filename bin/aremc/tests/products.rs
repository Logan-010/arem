use aremc::syntax::{ExprKind, Item, PatternKind, TypeKind};

fn binding_types(source: &str) -> Vec<String> {
    aremc::check(source)
        .unwrap()
        .bindings
        .iter()
        .map(|binding| binding.ty.to_string())
        .collect()
}

#[test]
fn products_bind_more_tightly_than_arrows_and_preserve_nested_arity() {
    let source = "let rotate (value : 'a * 'b * 'c) : 'b * 'c * 'a = match value with | (a, b, c) -> (b, c, a)\nlet nested (value : (I32 * Bool) * Char) = value\nlet function_argument (value : (I32 -> Bool) * Char) = value";
    let types = binding_types(source);
    assert_eq!(types[0], "('a * 'b * 'c) -> 'b * 'c * 'a");
    assert_eq!(types[1], "((I32 * Bool) * Char) -> (I32 * Bool) * Char");
    assert_eq!(types[2], "((I32 -> Bool) * Char) -> (I32 -> Bool) * Char");
    let parsed =
        aremc::parser::parse("let f (value : I32 * Bool -> Char * String) = value").unwrap();
    let Item::Let(binding) = &parsed.items[0] else {
        panic!()
    };
    let PatternKind::Binding(parameter) = &binding[0].parameters[0].kind else {
        panic!()
    };
    let TypeKind::Function { argument, result } = &parameter.annotation.as_ref().unwrap().kind
    else {
        panic!()
    };
    assert!(matches!(&argument.kind, TypeKind::Product(elements) if elements.len() == 2));
    assert!(matches!(&result.kind, TypeKind::Product(elements) if elements.len() == 2));
}

#[test]
fn tuple_values_patterns_and_annotations_have_precise_spans() {
    let source = "let value : (I32 * Bool) * Char = ((1, true), 'x')\nlet read value = match value with | ((number, flag), character) -> number";
    let parsed = aremc::parser::parse(source).unwrap();
    let Item::Let(binding) = &parsed.items[0] else {
        panic!()
    };
    let TypeKind::Product(elements) = &binding[0].annotation.as_ref().unwrap().kind else {
        panic!()
    };
    assert_eq!(elements.len(), 2);
    assert_eq!(
        &source[elements[0].span.start..elements[0].span.end],
        "(I32 * Bool)"
    );
    let ExprKind::Tuple(values) = &binding[0].value.kind else {
        panic!()
    };
    assert_eq!(values.len(), 2);
    assert_eq!(
        &source[binding[0].value.span.start..binding[0].value.span.end],
        "((1, true), 'x')"
    );
    let Item::Let(binding) = &parsed.items[1] else {
        panic!()
    };
    let ExprKind::Match { arms, .. } = &binding[0].value.kind else {
        panic!()
    };
    assert!(matches!(&arms[0].pattern.kind, PatternKind::Tuple(elements) if elements.len() == 2));
    assert_eq!(
        &source[arms[0].pattern.span.start..arms[0].pattern.span.end],
        "((number, flag), character)"
    );
}

#[test]
fn tuple_inference_propagates_context_to_ambiguous_record_elements() {
    let types = binding_types(
        "open Alloc.String (from)\ntype A = { value: I32 }\ntype B = { value: I32 }\nlet pair : A * B = ({ value = 1 }, { value = 2 })\nlet generic value = (value, true)\nlet result = generic (String.from \"owned\")",
    );
    assert!(types[0].ends_with("A * Standalone.B"), "{}", types[0]);
    assert_eq!(types[1], "'a -> 'a * Bool");
    assert_eq!(types[2], "String * Bool");
}

#[test]
fn tuple_borrowing_preserves_shared_element_types() {
    assert_eq!(
        binding_types(
            "let split (pair : &('a * 'b)) : &'a * &'b = match pair with | (a, b) -> (a, b)"
        ),
        ["&('a * 'b) -> &'a * &'b"]
    );
}

#[test]
fn tuple_arity_nested_shapes_and_duplicate_bindings_are_checked() {
    for source in [
        "let value : I32 * Bool = (1, true, 'x')",
        "let value : I32 * Bool * Char = ((1, true), 'x')",
        "let read (pair : I32 * Bool) = match pair with | (a, b, c) -> a",
        "let read (pair : I32 * Bool) = match pair with | (same, same) -> same",
        "let value : I32 * Bool = (true, 1)",
    ] {
        assert!(aremc::check(source).is_err(), "{source}");
    }
}

#[test]
fn coverage_preserves_correlations_between_product_elements() {
    let rows = [
        "(false, false)",
        "(false, true)",
        "(true, false)",
        "(true, true)",
    ];
    for mask in 1..16 {
        let arms = rows
            .iter()
            .enumerate()
            .filter(|(index, _)| mask & (1 << index) != 0)
            .map(|(_, row)| format!("| {row} -> true"))
            .collect::<Vec<_>>()
            .join(" ");
        let source = format!("let read (pair : Bool * Bool) = match pair with {arms}");
        assert_eq!(aremc::check(&source).is_ok(), mask == 15, "{source}");
    }
    assert!(aremc::check("let read (pair : Bool * Bool) = match pair with | (true, _) -> true | (_, true) -> true").unwrap_err().message.contains("(false, false)"));
}

#[test]
fn malformed_products_and_trailing_tuple_commas_are_rejected() {
    for source in [
        "let value : I32 * = 1",
        "let value : * Bool = true",
        "let value : I32 ** Bool = (1, true)",
        "let value = (1,)",
        "let value = (1, true,)",
        "let read value = match value with | (x,) -> x",
        "let read value = match value with | (, x) -> x",
    ] {
        assert!(aremc::parser::parse(source).is_err(), "{source}");
    }
    assert_eq!(
        binding_types("let unit = ()\nlet grouped = (42)\nlet arithmetic = 6 * 7"),
        ["Unit", "I32", "I32"]
    );
}

#[test]
fn list_uses_a_product_payload_not_a_node_record() {
    let checked = aremc::project::check_bundled(&["Alloc".into(), "List".into()]).unwrap();
    let list = &checked.entry().types["Alloc.List.List"];
    assert!(
        matches!(&list.constructors[1].payload, Some(aremc::infer::Type::Named { name, arguments }) if name == "@tuple" && arguments.len() == 2)
    );
    assert!(!checked.entry().type_exports.contains_key("Node"));
    assert!(aremc::check("open Alloc.List\nlet first (list : List<'a>) = match list with | Nil -> false | Cons (_, _) -> true").is_ok());
}
