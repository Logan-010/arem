fn signature(source: &str, name: &str) -> String {
    let checked = aremc::check(source).unwrap();
    checked
        .bindings
        .iter()
        .find(|binding| binding.name == name)
        .unwrap()
        .to_string()
}

#[test]
fn binding_signatures_determine_consuming_lambda_parameters() {
    assert_eq!(
        signature(
            "let invoke : FnOnce<FnOnce<I32, I32>, I32> = fun once action -> action 41",
            "invoke"
        ),
        "invoke : FnOnce<FnOnce<I32, I32>, I32>"
    );
}

#[test]
fn expression_annotations_determine_consuming_lambda_parameters() {
    assert_eq!(
        signature(
            "let invoke = (fun once action -> action 41 : FnOnce<FnOnce<I32, I32>, I32>)",
            "invoke"
        ),
        "invoke : FnOnce<FnOnce<I32, I32>, I32>"
    );
}

#[test]
fn known_higher_order_arguments_supply_lambda_parameter_types() {
    assert_eq!(
        signature(
            "let accept (invoke : FnOnce<FnOnce<I32, I32>, I32>) = invoke (fun once value -> value + 1)\nlet answer = accept (fun once action -> action 41)",
            "answer"
        ),
        "answer : I32"
    );
}

#[test]
fn callable_context_flows_through_lets_branches_and_matches() {
    for body in [
        "let unused = () in fun once action -> action 41",
        "if true then fun once action -> action 41 else fun once action -> action 0",
        "match true with | true -> fun once action -> action 41 | false -> fun once action -> action 0",
    ] {
        assert_eq!(
            signature(
                &format!("let invoke : FnOnce<FnOnce<I32, I32>, I32> = {body}"),
                "invoke"
            ),
            "invoke : FnOnce<FnOnce<I32, I32>, I32>"
        );
    }
}

#[test]
fn trait_signatures_determine_consuming_method_parameters() {
    let checked = aremc::check(
        "trait Run { let run : FnOnce<Self, Self> -> Self }\nimpl Run for I32 { let run action = action 41 }\nlet answer = Run.run (fun once (value : I32) -> value + 1)",
    )
    .unwrap();
    assert_eq!(checked.bindings[0].to_string(), "answer : I32");
}

#[test]
fn reusable_and_consuming_callable_contracts_remain_distinct() {
    for source in [
        "let wrong : FnOnce<I32, I32> = fun value -> value",
        "let wrong : I32 -> I32 = fun once value -> value",
        "let invoke : FnOnce<FnOnce<I32, I32>, I32> = fun once (action : I32 -> I32) -> action 41",
        "let accept (action : FnOnce<I32, I32>) = action 41\nlet wrong = accept (fun value -> value)",
    ] {
        let error = aremc::check(source).unwrap_err();
        assert!(error.message.contains("type mismatch"), "{source}\n{error}");
        assert!(error.message.contains("FnOnce"), "{source}\n{error}");
    }
}

#[test]
fn generic_callable_contracts_cannot_specialize_universal_parameters() {
    for source in [
        "let invoke<'a> : FnOnce<FnOnce<'a, 'a>, 'a> = fun once action -> action true",
        "trait Run { let run : FnOnce<'a, 'a> -> 'a -> 'a }\nimpl Run for I32 { let run action value = action true }",
    ] {
        assert!(aremc::check(source).is_err(), "{source}");
    }
}

#[test]
fn unconstrained_callable_parameters_still_default_to_reusable_functions() {
    assert_eq!(
        signature("let invoke action value = action value", "invoke"),
        "invoke : ('a -> 'b) -> 'a -> 'b"
    );
}

#[test]
fn recursive_binding_signatures_supply_callable_context() {
    assert_eq!(
        signature(
            "let rec invoke (count : I32) : FnOnce<FnOnce<I32, I32>, I32> = fun once action -> if count = 0 then action 41 else invoke (count - 1) action",
            "invoke"
        ),
        "invoke : I32 -> FnOnce<FnOnce<I32, I32>, I32>"
    );
}

#[test]
fn generic_contextual_callables_remain_polymorphic() {
    assert_eq!(
        signature(
            "let apply<'a, 'b> : FnOnce<FnOnce<'a, 'b>, FnOnce<'a, 'b>> = fun once action -> fun once value -> action value",
            "apply"
        ),
        "apply : FnOnce<FnOnce<'a, 'b>, FnOnce<'a, 'b>>"
    );
}

#[test]
fn arrow_runner_accepts_a_consuming_callback_on_each_invocation() {
    let checked = aremc::check(include_str!("../../../examples/Callables.arem")).unwrap();
    let run = checked
        .bindings
        .iter()
        .find(|binding| binding.name == "run")
        .unwrap();
    assert_eq!(
        run.to_string(),
        "run : FnOnce<String, IO<Unit>> -> IO<Unit>"
    );
}
