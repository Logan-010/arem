//! Binding-header syntax and source locations for explicit trait-bound checking.

use aremc::parser::parse;
use aremc::syntax::{ExprKind, Item};

#[test]
fn binding_headers_preserve_parameters_bounds_and_source_spans() {
    let source =
        "(* λ *) pub let min<'a: Core.Cmp.Ord + Clone, 'b> (left : 'a) (right : 'a) : 'a = left";
    let module = parse(source).unwrap();
    let Item::Let(binding) = &module.items[0] else {
        panic!()
    };
    let binding = &binding[0];
    assert!(binding.public);
    assert_eq!(binding.type_parameters.len(), 2);
    let parameter = &binding.type_parameters[0];
    assert_eq!(parameter.name, "a");
    assert_eq!(
        &source[parameter.span.start..parameter.span.end],
        "'a: Core.Cmp.Ord + Clone"
    );
    assert_eq!(parameter.bounds[0].path, ["Core", "Cmp", "Ord"]);
    assert_eq!(parameter.bounds[1].path, ["Clone"]);
    for bound in &parameter.bounds {
        assert_eq!(
            &source[bound.span.start..bound.span.end],
            bound.path.join(".")
        );
    }
    let parameter = &binding.type_parameters[1];
    assert_eq!(parameter.name, "b");
    assert!(parameter.bounds.is_empty());
    assert_eq!(&source[parameter.span.start..parameter.span.end], "'b");
    assert_eq!(binding.parameters.len(), 2);
}

#[test]
fn headers_work_on_recursive_local_bindings_and_next_to_equals() {
    let module = parse("let rec outer<'a> (x : 'a) = let inner<'b>=fun y -> y in inner x").unwrap();
    let Item::Let(binding) = &module.items[0] else {
        panic!()
    };
    let binding = &binding[0];
    assert!(binding.recursive);
    assert_eq!(binding.type_parameters[0].name, "a");
    let ExprKind::Let {
        bindings: group, ..
    } = &binding.value.kind
    else {
        panic!()
    };
    assert_eq!(group[0].type_parameters[0].name, "b");
}

#[test]
fn duplicate_parameters_and_bounds_point_to_the_duplicate() {
    for (source, text, message) in [
        ("let f<'a, 'a> x = x", "'a", "duplicate type parameter"),
        ("let f<'a: Ord + Ord> x = x", "Ord", "duplicate trait bound"),
        (
            "let f<'a: Core.Cmp.Ord + Core.Cmp.Ord> x = x",
            "Core.Cmp.Ord",
            "duplicate trait bound",
        ),
    ] {
        let error = parse(source).unwrap_err();
        assert!(error.message.contains(message), "{error}");
        assert_eq!(&source[error.span.start..error.span.end], text);
        assert!(error.span.start > source.find(text).unwrap());
    }
}

#[test]
fn malformed_headers_are_not_skipped() {
    for source in [
        "let f<> x = x",
        "let f<a> x = x",
        "let f<'a:> x = x",
        "let f<'a: + Ord> x = x",
        "let f<'a: Ord +> x = x",
        "let f<'a: Core.> x = x",
        "let f<'a: Ord,> x = x",
        "let f<'a: Ord x = x",
        "let f<'a: Ord<>> x = x",
        "let f<'a: Ord",
    ] {
        assert!(parse(source).is_err(), "{source}");
    }
}

#[test]
fn parameterized_bounds_preserve_explicit_arguments() {
    let module = parse("let f<'a: Ord<'b>, 'b> x = x").unwrap();
    let Item::Let(binding) = &module.items[0] else {
        panic!()
    };
    let binding = &binding[0];
    assert_eq!(binding.type_parameters[0].bounds[0].arguments.len(), 1);
}

#[test]
fn bounds_on_distinct_parameters_are_independent() {
    let module = parse("let f<'a: Ord, 'b: Ord> x = x").unwrap();
    let Item::Let(binding) = &module.items[0] else {
        panic!()
    };
    let binding = &binding[0];
    assert_eq!(binding.type_parameters.len(), 2);
    assert_eq!(binding.type_parameters[0].bounds[0].path, ["Ord"]);
    assert_eq!(binding.type_parameters[1].bounds[0].path, ["Ord"]);
}

#[test]
fn checking_never_silently_discards_explicit_generics() {
    let checked = aremc::check("let identity<'a> (x : 'a) : 'a = x").unwrap();
    assert_eq!(checked.bindings[0].ty.to_string(), "'a -> 'a");
    for source in [
        "pub let lesser<'a: Ord> (x : 'a) (y : 'a) = x < y",
        "let outer x = let identity<'a: Unknown> y = y in identity x",
        "let rec f<'a: Ord> x = f x",
    ] {
        let error = aremc::check(source).unwrap_err();
        assert!(error.message.contains("unknown trait bound"), "{error}");
        assert!(["Ord", "Unknown"].contains(&&source[error.span.start..error.span.end]));
    }
}

#[test]
fn polymorphic_annotations_and_operator_predicates_coexist() {
    let checked = aremc::check("let identity (x : 'a) : 'a = x\nlet less x y = x < y").unwrap();
    assert_eq!(checked.bindings[0].ty.to_string(), "'a -> 'a");
    assert_eq!(
        checked.bindings[1].to_string(),
        "less : 'a -> 'b -> Bool where 'a: Core.Cmp.PartialOrd.PartialOrd<'b>"
    );
}
