use super::*;

#[test]
fn rust_attributes_reject_unsupported_targets_and_unbalanced_input() {
    for (source, message) in [
        (
            "#[derive(\"Debug\")] foreign type Example = rust \"std::string::String\"",
            "source-defined type",
        ),
        (
            "#[rust(\"macros::annotate\", \")\")] type Example = { }",
            "balanced Rust attribute arguments",
        ),
        (
            "type Example = { #[derive(\"Debug\")] value : I32 }",
            "derive applies to a type",
        ),
    ] {
        assert!(
            parse(source).unwrap_err().message.contains(message),
            "{source}"
        );
    }
}

fn binding(source: &str) -> Binding {
    let mut module = parse(source).unwrap();
    assert_eq!(module.items.len(), 1);
    let Item::Let(mut group) = module.items.remove(0) else {
        panic!("expected binding")
    };
    assert_eq!(group.len(), 1);
    group.pop().unwrap()
}

#[test]
fn approved_entry_point_and_snake_case_escape_hatch() {
    let main = binding("let main : IO<Unit> = unsafe_perform_io action");
    assert_eq!(main.name, "main");
    assert!(main.parameters.is_empty());
    let TypeKind::Named { path, arguments } = main.annotation.unwrap().kind else {
        panic!()
    };
    assert_eq!(path, ["IO"]);
    assert!(
        matches!(&arguments[0].kind, TypeKind::Named { path, arguments } if path == &["Unit"] && arguments.is_empty())
    );
    let ExprKind::Apply { function, .. } = main.value.kind else {
        panic!()
    };
    assert_eq!(
        function.kind,
        ExprKind::Name(vec!["unsafe_perform_io".into()])
    );
}

#[test]
fn let_bind_preserves_scopes_annotations_and_spans() {
    let source = "let program = let* (value : String) = action in let* _ = next value in finish";
    let program = binding(source);
    let ExprKind::LetBind {
        parameter,
        action,
        body,
        depth: 1,
    } = &program.value.kind
    else {
        panic!()
    };
    let PatternKind::Binding(bound) = &parameter.kind else {
        panic!()
    };
    assert_eq!(bound.name, "value");
    assert!(bound.annotation.is_some());
    assert_eq!(&source[action.span.start..action.span.end], "action");
    assert!(matches!(&body.kind, ExprKind::LetBind { .. }));
    assert_eq!(
        &source[program.value.span.start..program.value.span.end],
        "let* (value : String) = action in let* _ = next value in finish"
    );
    for source in [
        "let program = let* x action in x",
        "let program = let* x = action",
        "let program = let* = action in x",
        "let program = let+ x = action in x",
        "let (let*) action continuation = action",
    ] {
        assert!(parse(source).is_err(), "{source}");
    }
}

#[test]
fn let_bind_tokens_require_adjacency_and_preserve_comment_priority() {
    let tokens = lex("let* x = action -- comment\n in x").unwrap();
    assert_eq!(tokens[0].kind, TokenKind::LetBind);
    assert_eq!(tokens[0].span, Span { start: 0, end: 4 });
    assert_eq!(lex("let *").unwrap()[0].kind, TokenKind::Let);
    assert_eq!(lex("let-- comment").unwrap()[0].kind, TokenKind::Let);
    let tokens = lex("let*-- comment\nx").unwrap();
    assert_eq!(tokens[0].kind, TokenKind::LetBind);
    assert_eq!(tokens.len(), 2);
    let program = binding("let program = let**** value = action in finish value");
    assert!(matches!(
        program.value.kind,
        ExprKind::LetBind { depth: 4, .. }
    ));
}

#[test]
fn module_visibility_is_explicit_and_spans_include_pub() {
    let source = "pub let rec shown x = x\nlet private x = x\npub opaque type Box<'a> = Box of 'a\npub foreign type Error = rust \"std::io::Error\"\npub foreign output : String -> IO<Result<Unit, Error>> = rust \"__arem::write_line\"\npub trait Monad { type Action<'a>; let pure : 'a -> Action<'a> }";
    let module = parse(source).unwrap();
    let Item::Let(public) = &module.items[0] else {
        panic!()
    };
    let public = &public[0];
    let Item::Let(private) = &module.items[1] else {
        panic!()
    };
    let private = &private[0];
    assert!(public.public && public.recursive);
    assert!(!private.public);
    assert!(source[public.span.start..public.span.end].starts_with("pub let rec"));
    assert!(matches!(&module.items[2], Item::Type(value) if value.public && value.opaque));
    assert!(matches!(&module.items[3], Item::Type(value) if value.public && value.rust.is_some()));
    assert!(matches!(&module.items[4], Item::Foreign(value) if value.public));
    assert!(matches!(&module.items[5], Item::Trait(value) if value.public));
    for source in [
        "pub impl Monad for IO {}",
        "let x = pub let y = 1 in y",
        "pub type Box = pub Box",
    ] {
        assert!(parse(source).is_err(), "{source}");
    }
}

#[test]
fn binding_chains_are_groups_of_recursive_members() {
    let source = "let rec even n = if n = 0 then true else odd (n - 1)\nand odd n = if n = 0 then false else even (n - 1)";
    let module = parse(source).unwrap();
    let Item::Let(group) = &module.items[0] else {
        panic!()
    };
    assert_eq!(group.len(), 2);
    assert_eq!(group[0].name, "even");
    assert_eq!(group[1].name, "odd");
    assert!(group[0].recursive && group[1].recursive);
    assert!(!group[0].public && !group[1].public);
    // The first member's span covers the whole chain, from `let`.
    assert_eq!(group[0].span.start, 0);
    assert!(source[..group[0].span.end].ends_with("odd (n - 1)"));
    // Later members start at their own name.
    assert!(source[group[1].span.start..].starts_with("odd"));
    // A single `let rec` stays a one-member group.
    let module = parse("let rec fact n = n").unwrap();
    let Item::Let(group) = &module.items[0] else {
        panic!()
    };
    assert_eq!(group.len(), 1);
    assert!(group[0].recursive);
    // A single non-recursive `let` is a one-member group without recursion.
    let module = parse("let x = 1").unwrap();
    let Item::Let(group) = &module.items[0] else {
        panic!()
    };
    assert_eq!(group.len(), 1);
    assert!(!group[0].recursive);
}

#[test]
fn pub_applies_to_whole_binding_chain() {
    let source = "pub let rec a x = x\nand b x = x";
    let module = parse(source).unwrap();
    let Item::Let(group) = &module.items[0] else {
        panic!()
    };
    assert!(group[0].public && group[1].public);
    assert!(source[group[0].span.start..].starts_with("pub"));
}

#[test]
fn binding_chain_diagnostics_are_precise() {
    let error = parse("let a x = b x\nand b x = x").unwrap_err();
    assert!(error.message.contains("`and` require `let rec`"), "{error}");
    let error = parse("let rec a x = a x\nand a x = x").unwrap_err();
    assert!(error.message.contains("duplicate name `a`"), "{error}");
    let error = parse("impl Identity for I32 { let id x = id x\nand id x = x }").unwrap_err();
    assert!(
        error
            .message
            .contains("trait implementation methods cannot be joined by `and`"),
        "{error}"
    );
    // Local chains use the same rules.
    let error = parse("let y = let a x = b x and b x = x in 0").unwrap_err();
    assert!(error.message.contains("`and` require `let rec`"), "{error}");
}

#[test]
fn field_punning_desugars_to_a_self_named_reference() {
    let module = parse("let x = 1\nlet record = { x }").unwrap();
    let Item::Let(group) = &module.items[1] else {
        panic!()
    };
    let value = &group[0].value;
    let ExprKind::Record { base, fields } = &value.kind else {
        panic!()
    };
    assert!(base.is_none());
    assert_eq!(fields.len(), 1);
    assert_eq!(fields[0].name, "x");
    assert_eq!(fields[0].value.kind, ExprKind::Name(vec!["x".into()]));
    // Punned and explicit fields may be mixed, in any order.
    let module = parse("let name = \"λ\"\nlet x = 1\nlet record = { name, x = 2 }").unwrap();
    let Item::Let(group) = &module.items[2] else {
        panic!()
    };
    let ExprKind::Record { base, fields } = &group[0].value.kind else {
        panic!()
    };
    assert!(base.is_none());
    assert_eq!(
        fields
            .iter()
            .map(|field| field.name.as_str())
            .collect::<Vec<_>>(),
        ["name", "x"]
    );
    assert_eq!(fields[0].value.kind, ExprKind::Name(vec!["name".into()]));
    assert!(matches!(
        &fields[1].value.kind,
        ExprKind::Number(crate::numeric::NumericLiteral::Integer {
            magnitude: 2,
            negative: false,
            suffix: None
        })
    ));
}

#[test]
fn field_punning_is_allowed_in_record_updates() {
    let source = "let data = 1\nlet updated = { record with data }";
    let module = parse(source).unwrap();
    let Item::Let(group) = &module.items[1] else {
        panic!()
    };
    let ExprKind::Record { base, fields } = &group[0].value.kind else {
        panic!()
    };
    let ExprKind::Name(path) = &base.as_ref().unwrap().kind else {
        panic!()
    };
    assert_eq!(path, &vec!["record".to_string()]);
    assert_eq!(fields.len(), 1);
    assert_eq!(fields[0].name, "data");
    assert_eq!(fields[0].value.kind, ExprKind::Name(vec!["data".into()]));
    // A field followed by `with` is still an update even when punning applies.
    let module = parse("let record = { record with data = 1 }").unwrap();
    let Item::Let(group) = &module.items[0] else {
        panic!()
    };
    let ExprKind::Record { base, fields } = &group[0].value.kind else {
        panic!()
    };
    assert!(base.is_some());
    assert_eq!(fields[0].name, "data");
}

#[test]
fn foreign_macros_record_declared_purity() {
    for (modifier, expected) in [("", false), ("pure ", true)] {
        let source = format!("foreign {modifier}macro join = rust \"core::concat\"");
        let module = parse(&source).unwrap();
        let Item::ForeignMacro(declaration) = &module.items[0] else {
            panic!("{source}")
        };
        assert_eq!(declaration.name, "join");
        assert_eq!(declaration.rust, "core::concat");
        assert_eq!(declaration.pure, expected);
        assert_eq!(source[declaration.span.start..declaration.span.end], source);
    }
    for source in [
        "foreign safe macro join = rust \"core::concat\"",
        "foreign unsafe macro join = rust \"core::concat\"",
        "foreign macro join = rust \"core::concat\" trust pure",
        "foreign internal macro join = rust \"core::concat\"",
        "pub foreign pure macro join = rust \"core::concat\"",
        "pure foreign macro join = rust \"core::concat\"",
    ] {
        assert!(parse(source).is_err(), "{source}");
    }
}

#[test]
fn unsafe_blocks_require_parentheses_and_accept_an_annotated_expression() {
    let value = binding("let value = unsafe (call 1 : I32)").value;
    assert!(
        matches!(value.kind, ExprKind::Unsafe(body) if matches!(body.kind, ExprKind::Annotated { .. }))
    );
    assert!(parse("let value = unsafe call 1").is_err());
}

#[test]
fn test_headers_do_not_reserve_the_value_name() {
    let source = "let test value = value\nlet compare value = test value = 1\n\
                  test first = ();; test second = ()";
    let module = parse(source).unwrap();
    assert!(matches!(&module.items[0], Item::Let(bindings) if bindings[0].name == "test"));
    assert!(matches!(&module.items[1], Item::Let(bindings) if bindings[0].name == "compare"));
    assert!(matches!(&module.items[2], Item::Test(test) if test.name == "first"));
    assert!(matches!(&module.items[3], Item::Test(test) if test.name == "second"));
}

#[test]
fn public_open_is_a_reexport_marker() {
    let module = parse("open public Core.Num (add)\nopen public Core.Bool").unwrap();
    let Item::Open {
        public: first_public,
        rust: first_rust,
        selectors: first_selectors,
        ..
    } = &module.items[0]
    else {
        panic!()
    };
    assert!(*first_public && !first_rust);
    assert_eq!(
        first_selectors.clone(),
        Some(vec![ImportSelector {
            name: "add".to_owned(),
            constructors: None,
        }])
    );
    let Item::Open {
        public: second_public,
        selectors: second_selectors,
        ..
    } = &module.items[1]
    else {
        panic!()
    };
    assert!(*second_public && second_selectors.is_none());
    let plain = parse("open Core.Num").unwrap();
    let Item::Open { public, .. } = &plain.items[0] else {
        panic!()
    };
    assert!(!public);
    let rust = parse("open public rust Core.Num").unwrap();
    let Item::Open { public, rust, .. } = &rust.items[0] else {
        panic!()
    };
    assert!(*public && *rust);
    for source in [
        "pub open Core.Num",
        "pub pub open Core.Num",
        "open public unopen Core.Num",
    ] {
        assert!(parse(source).is_err(), "{source}");
    }
}

#[test]
fn unopen_supports_source_ordered_selectors() {
    assert!(matches!(
        parse("-- comment\nunopen Core.Prelude\nlet x = 1")
            .unwrap()
            .items[0],
        Item::Unopen {
            selectors: None,
            ..
        }
    ));
    for source in [
        "let x = 1\nunopen Core.Prelude (abs)",
        "open Core.Num\nunopen Core.Num",
        "unopen Other (Thing, Thing (Make))",
    ] {
        assert!(parse(source).is_ok(), "{source}");
    }
}

#[test]
fn import_selectors_keep_types_and_constructors_separate() {
    for directive in ["open", "unopen"] {
        let module = parse(&format!(
            "{directive} Core.Result (Result, Result (Ok, Err), map)"
        ))
        .unwrap();
        let selectors = match &module.items[0] {
            Item::Open {
                selectors: Some(selectors),
                ..
            }
            | Item::Unopen {
                selectors: Some(selectors),
                ..
            } => selectors,
            _ => panic!("missing selectors"),
        };
        assert_eq!(selectors.len(), 3);
        assert_eq!(selectors[0].constructors, None);
        assert_eq!(
            selectors[1].constructors,
            Some(vec!["Ok".into(), "Err".into()])
        );
        for list in [
            "()",
            "(Result ())",
            "(Result (Ok,))",
            "(Result,)",
            "(Result (Ok)",
        ] {
            assert!(
                parse(&format!("{directive} Core.Result {list}")).is_err(),
                "{list}"
            );
        }
    }
}

#[test]
fn algebraic_declarations_preserve_each_constructor_and_payload() {
    let source = "pub type Result<'a, 'e> = | Ok of 'a | Err of 'e | Empty";
    let module = parse(source).unwrap();
    let Item::Type(declaration) = &module.items[0] else {
        panic!()
    };
    assert!(declaration.public);
    assert_eq!(declaration.parameters, ["a", "e"]);
    assert_eq!(declaration.constructors.len(), 3);
    assert_eq!(declaration.constructors[0].name, "Ok");
    assert!(declaration.constructors[0].payload.is_some());
    assert_eq!(declaration.constructors[1].name, "Err");
    assert!(declaration.constructors[2].payload.is_none());
    for constructor in &declaration.constructors {
        assert!(
            source[constructor.span.start..constructor.span.end].starts_with(&constructor.name)
        );
    }
}

#[test]
fn matches_parse_nullary_payload_and_catch_all_patterns() {
    let module = parse("let f x = match x with | Some (value : I32) -> value | None -> 0\nlet g x = match x with | original -> original\nlet h x = match x with | _ -> 0").unwrap();
    let Item::Let(binding) = &module.items[0] else {
        panic!()
    };
    let ExprKind::Match { arms, .. } = &binding[0].value.kind else {
        panic!()
    };
    assert_eq!(arms.len(), 2);
    assert!(
        matches!(&arms[0].pattern.kind, PatternKind::Constructor { payload: Some(payload), .. } if matches!(payload.kind, PatternKind::Annotated { .. }))
    );
    assert!(matches!(
        &arms[1].pattern.kind,
        PatternKind::Constructor { payload: None, .. }
    ));
    let Item::Let(binding) = &module.items[1] else {
        panic!()
    };
    assert!(
        matches!(&binding[0].value.kind, ExprKind::Match { arms, .. } if matches!(&arms[0].pattern.kind, PatternKind::Binding(parameter) if parameter.name == "original"))
    );
    for source in [
        "type T = A |",
        "type T = A of | B",
        "let f x = match x with",
        "let f x = match x with | Some (Some value -> value | None -> 0",
        "let f x = match x with | Some value when -> value | None -> 0",
    ] {
        assert!(parse(source).is_err(), "{source}");
    }
}

#[test]
fn alternatives_and_aliases_parse_as_arm_patterns() {
    let first =
        binding("let f value = match value with | Some original | None -> original | _ -> 0");
    let ExprKind::Match { arms, .. } = &first.value.kind else {
        panic!()
    };
    assert_eq!(arms.len(), 2);
    let PatternKind::Alternatives(alternatives) = &arms[0].pattern.kind else {
        panic!()
    };
    assert_eq!(alternatives.len(), 2);
    assert!(
        matches!(&alternatives[0].kind, PatternKind::Constructor { path, payload: Some(payload), .. } if path == &["Some"] && matches!(payload.kind, PatternKind::Binding(ref parameter) if parameter.name == "original"))
    );
    assert!(
        matches!(&alternatives[1].kind, PatternKind::Constructor { path, payload } if path == &["None"] && payload.is_none())
    );
    let aliased =
        binding("let f value = match value with | original as Some (inner) -> inner | _ -> 0");
    let ExprKind::Match { arms, .. } = &aliased.value.kind else {
        panic!()
    };
    let PatternKind::Alias { name, pattern } = &arms[0].pattern.kind else {
        panic!()
    };
    assert_eq!(name, "original");
    assert!(
        matches!(&pattern.kind, PatternKind::Constructor { path, payload: Some(payload), .. } if path == &["Some"] && matches!(payload.kind, PatternKind::Binding(ref parameter) if parameter.name == "inner"))
    );
    for malformed in [
        "let f value = match value with | (original | inner) -> original",
        "let f value = match value with | Some original as None -> 0",
        "let f value = match value with | _ as original -> 0",
        "let f value = match value with | original | inner | -> 0",
    ] {
        assert!(parse(malformed).is_err(), "{malformed}");
    }
}

#[test]
fn nested_literal_patterns_and_guards_have_precise_spans() {
    let source = "let f value = match value with | Some (Ok (-42 : I32)) when true -> 1 | _ -> 0";
    let module = parse(source).unwrap();
    let Item::Let(binding) = &module.items[0] else {
        panic!()
    };
    let ExprKind::Match { arms, .. } = &binding[0].value.kind else {
        panic!()
    };
    let outer = &arms[0].pattern;
    assert_eq!(
        &source[outer.span.start..outer.span.end],
        "Some (Ok (-42 : I32))"
    );
    let PatternKind::Constructor {
        payload: Some(inner),
        ..
    } = &outer.kind
    else {
        panic!()
    };
    assert_eq!(
        &source[inner.span.start..inner.span.end],
        "(Ok (-42 : I32))"
    );
    let guard = arms[0].guard.as_ref().unwrap();
    assert_eq!(&source[guard.span.start..guard.span.end], "true");
    assert!(arms[1].guard.is_none());
    for literal in ["-42", "42", "true", "false", "\"λ\"", "'λ'", "()"] {
        assert!(parse(&format!("let f x = match x with | {literal} -> 0 | _ -> 1")).is_ok());
    }
    for malformed in [
        "Some (Ok x",
        "Some x y",
        "-true",
        "Some (x, x,)",
        "Some (Ok x) when",
        "Some x |",
    ] {
        assert!(
            parse(&format!(
                "let f value = match value with | {malformed} -> 0"
            ))
            .is_err(),
            "{malformed}"
        );
    }
}

#[test]
fn implementations_use_rust_style_generic_headers() {
    let module = parse("impl<'a> Monad for IO<'a> { type Action<'b> = IO<'b>; let pure value = pure value; let bind action next = bind action next }").unwrap();
    assert!(
        matches!(&module.items[0], Item::Impl(value) if value.parameters == ["a"] && matches!(&value.target.kind, TypeKind::Named { path, arguments } if path == &["IO"] && arguments.len() == 1))
    );
    for source in ["impl<'a, 'a> Monad for IO<'a> {}", "impl<> Monad for IO {}"] {
        assert!(parse(source).is_err(), "{source}");
    }
}

#[test]
fn imports_and_multiple_bindings_without_terminators() {
    let module = parse("open Module.Sub\nopen rust Rayon.Prelude\nlet x = 1\nlet y = x").unwrap();
    assert_eq!(module.items.len(), 4);
    assert!(
        matches!(&module.items[0], Item::Open { rust: false, path, .. } if path == &["Module", "Sub"])
    );
    assert!(
        matches!(&module.items[1], Item::Open { rust: true, path, .. } if path == &["Rayon", "Prelude"])
    );
}

#[test]
fn typed_positional_parameters_and_return_annotation() {
    let add = binding("let add (x : Number) y : Number = x + y");
    assert_eq!(add.parameters.len(), 2);
    let PatternKind::Binding(first) = &add.parameters[0].kind else {
        panic!()
    };
    let PatternKind::Binding(second) = &add.parameters[1].kind else {
        panic!()
    };
    assert!(first.annotation.is_some());
    assert!(second.annotation.is_none());
    assert!(add.annotation.is_some());
}

#[test]
fn nested_generic_closers_and_adjacent_binding_equals() {
    for source in [
        "let x : IO<IO<Unit>> = action",
        "let x : IO<IO<Unit>>=action",
    ] {
        let x = binding(source);
        let ty = x.annotation.unwrap();
        assert_eq!(ty.span.start, 8);
        assert_eq!(ty.span.end, 20);
        let TypeKind::Named { arguments, .. } = ty.kind else {
            panic!()
        };
        assert!(
            matches!(&arguments[0].kind, TypeKind::Named { path, arguments } if path == &["IO"] && arguments.len() == 1)
        );
    }
}

#[test]
fn generic_arguments_and_right_associative_function_types() {
    let x = binding("let x : Result<'a, Error> -> 'b -> IO<Unit> = f");
    let TypeKind::Function { argument, result } = x.annotation.unwrap().kind else {
        panic!()
    };
    assert!(matches!(argument.kind, TypeKind::Named { arguments, .. } if arguments.len() == 2));
    assert!(matches!(result.kind, TypeKind::Function { .. }));
}

#[test]
fn parenthesized_function_type() {
    let x = binding("let x : (Number -> Number) -> Number = f");
    let TypeKind::Function { argument, .. } = x.annotation.unwrap().kind else {
        panic!()
    };
    assert!(matches!(argument.kind, TypeKind::Function { .. }));
}

#[test]
fn arithmetic_precedence_and_left_associativity() {
    let x = binding("let x = 10 - 2 - 3 * 4");
    let ExprKind::Binary {
        operator,
        left,
        right,
    } = x.value.kind
    else {
        panic!()
    };
    assert_eq!(operator, "-");
    assert!(matches!(left.kind, ExprKind::Binary { operator, .. } if operator == "-"));
    assert!(matches!(right.kind, ExprKind::Binary { operator, .. } if operator == "*"));
}

#[test]
fn application_is_curried_and_binds_tightly() {
    let x = binding("let x = add 1 2 + 3");
    let ExprKind::Binary { left, .. } = x.value.kind else {
        panic!()
    };
    let ExprKind::Apply { function, argument } = left.kind else {
        panic!()
    };
    assert_eq!(
        argument.kind,
        ExprKind::Number(crate::numeric::NumericLiteral::integer(2))
    );
    assert!(matches!(function.kind, ExprKind::Apply { .. }));
}

#[test]
fn local_bindings_functions_and_conditionals() {
    let x = binding("let rec f x = let y = x in if true then (fun z -> z) y else f x");
    assert!(x.recursive);
    let ExprKind::Let { body, .. } = x.value.kind else {
        panic!()
    };
    assert!(matches!(body.kind, ExprKind::If { .. }));
}

#[test]
fn expression_annotations_and_unit() {
    let x = binding("let x = (action : IO<Unit>)");
    assert!(matches!(x.value.kind, ExprKind::Annotated { .. }));
    assert_eq!(binding("let x = ()").value.kind, ExprKind::Unit);
}

#[test]
fn unary_minus_and_grouping() {
    let x = binding("let x = -(1 + 2)");
    let ExprKind::Unary { operand, .. } = x.value.kind else {
        panic!()
    };
    assert!(matches!(operand.kind, ExprKind::Binary { .. }));
}

#[test]
fn generic_parsing_does_not_split_expression_comparisons() {
    let x = binding("let x : IO<Unit>= wrap (a >= b)");
    let ExprKind::Apply { argument, .. } = x.value.kind else {
        panic!()
    };
    assert!(matches!(argument.kind, ExprKind::Binary { operator, .. } if operator == ">="));
}

#[test]
fn comparison_and_boolean_precedence() {
    let x = binding("let x = a + b > c && false || true");
    let ExprKind::Binary { operator, left, .. } = x.value.kind else {
        panic!()
    };
    assert_eq!(operator, "||");
    let ExprKind::Binary { operator, left, .. } = left.kind else {
        panic!()
    };
    assert_eq!(operator, "&&");
    let ExprKind::Binary { operator, left, .. } = left.kind else {
        panic!()
    };
    assert_eq!(operator, ">");
    assert!(matches!(left.kind, ExprKind::Binary { operator, .. } if operator == "+"));
}

#[test]
fn qualified_type_and_value_paths() {
    let x = binding("let x : Module.Sub.Value = Module.Sub.value");
    assert!(
        matches!(x.annotation.unwrap().kind, TypeKind::Named { path, .. } if path == ["Module", "Sub", "Value"])
    );
    assert_eq!(
        x.value.kind,
        ExprKind::Name(vec!["Module".into(), "Sub".into(), "value".into()])
    );
}

#[test]
fn missing_expression_reports_eof() {
    let error = parse("let x =").unwrap_err();
    assert_eq!(error.span, Span { start: 7, end: 7 });
    assert!(error.message.contains("expression"));
}

#[test]
fn malformed_and_unsupported_syntax_is_not_ignored() {
    for source in [
        "let = 1",
        "let x : IO<> = f",
        "let x : IO<Unit = f",
        "open Module.",
        "let x = (1",
        "let x = if true then 1",
        "let x = let y = 1",
        "let x = fun -> 1",
        "let x = fun y",
        "let x = 1 @ 2",
        "let f ~x = x",
        "let f ?x = x",
        "type t = A |",
    ] {
        assert!(parse(source).is_err(), "accepted {source:?}");
    }
}

#[test]
fn byte_spans_include_grouping_and_unicode_literals() {
    let x = binding("let x = (\"λ\")");
    assert_eq!(x.span, Span { start: 0, end: 14 });
    assert_eq!(x.value.span, Span { start: 8, end: 14 });
}

#[test]
fn empty_modules_and_double_semicolon_separators() {
    assert!(parse("(* empty *)").unwrap().items.is_empty());
    assert_eq!(parse(";; let x = 1;; let y = 2;;").unwrap().items.len(), 2);
}
