use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Command;

use aremc::infer::{TraitDefinition, TraitInstance, Type, TypeAlias, normalize_type};
use aremc::lexer::Span;

fn named(name: &str, arguments: Vec<Type>) -> Type {
    Type::Named {
        name: name.into(),
        arguments,
    }
}

fn projection(argument: Type) -> Type {
    named("@projection:Test::Output", vec![argument])
}

fn normalize(value: &Type, output: Type) -> Result<Type, String> {
    let traits = BTreeMap::from([(
        "Test".into(),
        TraitDefinition {
            public: false,
            self_name: "Test.Self".into(),
            parameters: vec![],
            rust: None,
            rust_methods: BTreeMap::new(),
            associated: BTreeMap::from([("Output".into(), "Test.Output".into())]),
            methods: BTreeMap::new(),
        },
    )]);
    let instances = BTreeMap::from([(
        ("Test".into(), "I32".into(), vec![]),
        TraitInstance {
            aliases: BTreeMap::from([(
                "Test.Output".into(),
                TypeAlias {
                    parameters: vec![],
                    value: output,
                },
            )]),
            methods: BTreeMap::new(),
            foreign: false,
            module: PathBuf::new(),
            span: Span { start: 0, end: 0 },
        },
    )]);
    normalize_type(value, &traits, &instances)
}

#[test]
fn projection_cycles_identify_the_repeated_projection() {
    let value = projection(named("I32", vec![]));
    let error = normalize(&value, value.clone()).unwrap_err();
    assert_eq!(error, "cyclic associated projection `Test.Output<I32>`");

    let error = normalize(&value, named("Box", vec![value.clone()])).unwrap_err();
    assert!(error.contains("cyclic associated projection"), "{error}");
}

#[test]
fn repeated_independent_projections_and_nested_identity_projections_are_valid() {
    let leaf = named("I32", vec![]);
    let value = named(
        "Pair",
        vec![projection(leaf.clone()), projection(leaf.clone())],
    );
    assert_eq!(
        normalize(&value, leaf.clone()).unwrap(),
        named("Pair", vec![leaf.clone(), leaf.clone()])
    );
    assert_eq!(
        normalize(&projection(projection(leaf.clone())), leaf.clone()).unwrap(),
        leaf
    );
}

#[test]
fn ordinary_type_nesting_does_not_consume_the_projection_budget() {
    let mut value = named("I32", vec![]);
    for _ in 0..140 {
        value = named("Box", vec![value]);
    }
    assert_eq!(normalize(&value, named("Bool", vec![])).unwrap(), value);
}

fn alias_chain(length: usize) -> String {
    let mut source = String::from("unopen Core.Prelude\ntrait Chain {\n");
    for index in 0..length {
        source.push_str(&format!("type A{index};\n"));
    }
    source.push_str("}\nimpl Chain for I32 {\n");
    for index in 0..length - 1 {
        source.push_str(&format!("type A{index} = A{};\n", index + 1));
    }
    source.push_str(&format!("type A{} = I32\n}}\n", length - 1));
    source
}

#[test]
fn excessive_alias_chains_produce_source_located_diagnostics() {
    for length in [129, 140] {
        let source = alias_chain(length);
        let error = aremc::check(&source).unwrap_err();
        assert!(
            error
                .message
                .contains("associated type expansion limit exceeded"),
            "{error}"
        );
        assert!(source[error.span.start..error.span.end].starts_with("impl Chain"));
    }
}

#[test]
fn short_alias_chains_remain_valid() {
    for length in [32, 128] {
        aremc::check(&alias_chain(length)).unwrap();
    }
}

#[test]
fn excessive_alias_chains_fail_cli_emission_without_creating_output() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/aremc-normalization-tests")
        .join(std::process::id().to_string());
    std::fs::create_dir_all(&root).unwrap();
    let input = root.join("Main.arem");
    std::fs::write(&input, alias_chain(1400)).unwrap();
    for mode in ["--check", "--emit-rust", "--emit-rust-bin"] {
        let output = root.join(format!("{mode}.rs"));
        let mut command = Command::new(env!("CARGO_BIN_EXE_aremc"));
        command.arg(mode).arg(&input);
        if mode != "--check" {
            command.arg("-o").arg(&output);
        }
        let result = command.output().unwrap();
        assert_eq!(result.status.code(), Some(1), "{result:?}");
        let stderr = String::from_utf8(result.stderr).unwrap();
        assert!(
            stderr.contains("associated type expansion limit exceeded"),
            "{stderr}"
        );
        assert!(stderr.contains("Main.arem:"), "{stderr}");
        assert!(!output.exists());
    }
    std::fs::remove_file(input).unwrap();
    std::fs::remove_dir(root).unwrap();
}

#[test]
fn noncyclic_projection_chains_have_a_controlled_expansion_limit() {
    let traits = BTreeMap::from([(
        "Test".into(),
        TraitDefinition {
            public: false,
            self_name: "Test.Self".into(),
            parameters: vec![],
            rust: None,
            rust_methods: BTreeMap::new(),
            associated: BTreeMap::from([("Output".into(), "Test.Output".into())]),
            methods: BTreeMap::new(),
        },
    )]);
    let instances = (0..140)
        .map(|index| {
            (
                ("Test".into(), format!("T{index}"), vec![]),
                TraitInstance {
                    aliases: BTreeMap::from([(
                        "Test.Output".into(),
                        TypeAlias {
                            parameters: vec![],
                            value: projection(named(&format!("T{}", index + 1), vec![])),
                        },
                    )]),
                    methods: BTreeMap::new(),
                    foreign: false,
                    module: PathBuf::new(),
                    span: Span { start: 0, end: 0 },
                },
            )
        })
        .collect();
    let error = normalize_type(&projection(named("T0", vec![])), &traits, &instances).unwrap_err();
    assert!(
        error.contains("associated projection normalization limit exceeded"),
        "{error}"
    );
    assert!(error.contains("Test.Output<T128>"), "{error}");
}
