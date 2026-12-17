use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
mod support;

use aremc::{infer, parser};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn types(source: &str) -> Vec<String> {
    infer::check(&parser::parse(source).unwrap())
        .unwrap()
        .bindings
        .iter()
        .map(|binding| binding.ty.to_string())
        .collect()
}

fn rejects(source: &str, message: &str) {
    let error = match parser::parse(source) {
        Ok(module) => infer::check(&module).unwrap_err().message,
        Err(error) => error.message,
    };
    assert!(error.contains(message), "{source}\n{error}");
}

struct Fixture {
    root: PathBuf,
    files: Vec<PathBuf>,
}

impl Fixture {
    fn new(source: &str) -> Self {
        let parent =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/aremc-numeric-tests");
        fs::create_dir_all(&parent).unwrap();
        let root = parent.join(format!(
            "{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let mut fixture = Self {
            root,
            files: Vec::new(),
        };
        fixture.write("Main.arem", source);
        fixture
    }
    fn write(&mut self, name: &str, source: &str) {
        let path = self.root.join(name);
        fs::write(&path, support::hosted_source(source).as_bytes()).unwrap();
        self.files.push(path);
    }
    fn run(&mut self, assertions: Option<&str>) -> std::process::Output {
        self.run_profile(assertions, false, false)
    }

    fn run_profile(
        &mut self,
        assertions: Option<&str>,
        overflow_checks: bool,
        optimized: bool,
    ) -> std::process::Output {
        let checked = aremc::project::check_file(&self.root.join("Main.arem"), None).unwrap();
        let code = if assertions.is_some() {
            aremc::codegen::emit_rust(&checked)
        } else {
            aremc::executable::emit_rust_bin(&checked)
        }
        .unwrap();
        self.write("generated.rs", &code);
        let source = if let Some(assertions) = assertions {
            self.write(
                "harness.rs",
                &format!(
                    "mod generated {{ include!(\"generated.rs\"); }}\nfn main() {{ {assertions} }}"
                ),
            );
            "harness.rs"
        } else {
            "generated.rs"
        };
        let program = self.root.join("program");
        self.files.push(program.clone());
        let output = Command::new("rustc")
            .args(["--edition=2024", "-Dwarnings", "-C"])
            .arg(format!("overflow-checks={overflow_checks}"))
            .arg("-C")
            .arg(if optimized {
                "opt-level=3"
            } else {
                "opt-level=0"
            })
            .arg(self.root.join(source))
            .arg("-o")
            .arg(&program)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}\n{code}",
            String::from_utf8_lossy(&output.stderr)
        );
        Command::new(program).output().unwrap()
    }
    fn stdout(&mut self, expected: &str) {
        let output = self.run(None);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(String::from_utf8(output.stdout).unwrap(), expected);
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        for file in &self.files {
            let _ = fs::remove_file(file);
        }
        let _ = fs::remove_dir(&self.root);
    }
}

#[test]
fn suffixes_select_all_ten_numeric_types() {
    assert_eq!(
        types(
            "let a=1u64\nlet b=1u32\nlet c=1u16\nlet d=1u8\nlet e=1i64\nlet f=1i32\nlet g=1i16\nlet h=1i8\nlet i=1.0f64\nlet j=1.0f32"
        ),
        [
            "U64", "U32", "U16", "U8", "I64", "I32", "I16", "I8", "F64", "F32"
        ]
    );
    assert_eq!(
        types("let a=1f32\nlet b=1e2\nlet c=1_000.25e-2f64"),
        ["F32", "F64", "F64"]
    );
}

#[test]
fn context_selects_numeric_types_and_unconstrained_bindings_default() {
    assert_eq!(
        types(
            "let a : U8 = 1\nlet b : I16 = -2\nlet c : F32 = 1.5\nlet d = 1\nlet e = 1.0\nlet f (x : U16) = x + 1\nlet g : F32 -> F32 = fun x -> x + 1.0"
        ),
        ["U8", "I16", "F32", "I32", "F64", "U16 -> U16", "F32 -> F32"]
    );
    assert_eq!(
        types("let id x = x\nlet a : U8 = id 2\nlet f x = x + x\nlet g (x : F32) = -x / 2.0"),
        [
            "'a -> 'a",
            "U8",
            "'a -> Core.Ops.Add.Output<'a, 'a>",
            "F32 -> F32"
        ]
    );
    assert_eq!(types("let x = 1\nlet y : U8 = x"), ["U8", "U8"]);
    rejects(
        "let x = 1\nlet y : U8 = x\nlet z : I32 = x",
        "type mismatch",
    );
}

#[test]
fn boundaries_and_signed_minimum_literals_check() {
    for literal in [
        "18446744073709551615u64",
        "4294967295u32",
        "65535u16",
        "255u8",
        "9223372036854775807i64",
        "-9223372036854775808i64",
        "2147483647i32",
        "-2147483648i32",
        "32767i16",
        "-32768i16",
        "127i8",
        "-128i8",
        "3.4028235e38f32",
        "1.7976931348623157e308f64",
    ] {
        types(&format!("let value = {literal}"));
    }
    assert_eq!(
        types("let x : U64 = 18446744073709551615\nlet y : I64 = -9223372036854775808"),
        ["U64", "I64"]
    );
    for literal in [
        "256u8",
        "65536u16",
        "4294967296u32",
        "9223372036854775808i64",
        "128i8",
        "-129i8",
        "2147483648",
        "1e39f32",
        "1e309f64",
    ] {
        rejects(&format!("let value = {literal}"), "out of range");
    }
    rejects("let x = 18446744073709551616u64", "U64 magnitude range");
}

#[test]
fn numeric_mismatches_unsigned_negation_and_old_int_are_rejected() {
    for source in [
        "let x = 1u8 + 1u16",
        "let x : U8 = 1i8",
        "let x = 1 + 1.0",
        "let x : F32 = 1",
        "let x : I32 = 1.0",
        "let x = -1u8",
        "let f (x : U8) = -x",
        "let x = true + false",
        "let x = min 1u8 2u16",
    ] {
        rejects(source, "type mismatch");
    }
    rejects("let f (x : Int) = x", "unknown type `Int`");
    for suffix in ["u128", "usize", "U64", "wat"] {
        rejects(&format!("let x=1{suffix}"), "unknown numeric suffix");
    }
    rejects("let x=1.0u64", "f32 or f64 suffix");
    for source in ["let x=1e", "let x=1e+", "let x=1e_f64"] {
        rejects(source, "exponent");
    }
}

#[test]
fn both_backends_preserve_widths_and_native_float_arithmetic() {
    let source = "pub let u64_id (x : U64) = x\npub let u32_id (x : U32) = x\npub let u16_id (x : U16) = x\npub let u8_id (x : U8) = x\npub let i64_id (x : I64) = x\npub let i32_id (x : I32) = x\npub let i16_id (x : I16) = x\npub let i8_id (x : I8) = x\npub let f64_add (x : F64) = x + 0.5\npub let f32_div (x : F32) = -x / 2.0";
    let output = Fixture::new(source).run(Some("let _: u64 = generated::u64_id(u64::MAX); let _: u32 = generated::u32_id(u32::MAX); let _: u16 = generated::u16_id(u16::MAX); let _: u8 = generated::u8_id(u8::MAX); let _: i64 = generated::i64_id(i64::MIN); let _: i32 = generated::i32_id(i32::MIN); let _: i16 = generated::i16_id(i16::MIN); let _: i8 = generated::i8_id(i8::MIN); let x: f64 = generated::f64_add(1.0); assert_eq!(x, 1.5); let y: f32 = generated::f32_div(3.0); assert_eq!(y, -1.5);"));
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    Fixture::new("open Core.IO\nlet x : U64 = 18446744073709551615u64\nlet y : I64 = -9223372036854775808i64\nlet main = if x > 1 && y < -1 && 1.5f32 + 0.5 = 2.0 && -2.0f64 / 2.0 = -1.0 then print_line \"native numbers\" else pure ()")
        .stdout("native numbers\n");
}

#[test]
fn literal_arithmetic_runs_at_runtime_and_respects_the_rust_profile() {
    for optimized in [false, true] {
        for overflow_checks in [false, true] {
            for (expression, wrapped) in [
                ("255u8 + 1", "0u8"),
                ("0u16 - 1", "65535u16"),
                ("127i8 * 2", "-2i8"),
                ("-(-128i8)", "-128i8"),
            ] {
                let output = Fixture::new(&format!(
                    "open Core.IO\nlet value = {expression}\nlet main = if value = {wrapped} then print_line \"wrapped\" else print_line \"wrong\""
                )).run_profile(None, overflow_checks, optimized);
                assert_eq!(
                    output.status.success(),
                    !overflow_checks,
                    "{expression}, checks={overflow_checks}, optimized={optimized}: {}",
                    String::from_utf8_lossy(&output.stderr)
                );
                assert_eq!(
                    output.stdout,
                    if overflow_checks {
                        b"".as_slice()
                    } else {
                        b"wrapped\n".as_slice()
                    }
                );
            }
            for expression in ["-128i8 / -1", "1u64 / 0"] {
                let output = Fixture::new(&format!(
                    "open Core.IO\nlet failure = {expression}\nlet main = print_line \"never\""
                ))
                .run_profile(None, overflow_checks, optimized);
                assert!(!output.status.success(), "{expression}");
                assert!(output.stdout.is_empty());
            }
        }
    }
}

#[test]
fn ieee_floats_keep_nan_infinity_and_signed_zero_in_both_profiles() {
    for overflow_checks in [false, true] {
        let output = Fixture::new("pub let negate (x : F32) = -x\npub let add (x : F64) y = x + y\npub let sub (x : F32) y = x - y\npub let mul (x : F64) y = x * y\npub let div (x : F64) y = x / y")
            .run_profile(Some("assert_eq!(generated::negate(0.0).to_bits(), (-0.0f32).to_bits()); assert_eq!(generated::negate(-0.0).to_bits(), 0.0f32.to_bits()); assert!(generated::negate(f32::NAN).is_nan()); assert_eq!(generated::add(f64::MAX, f64::MAX), f64::INFINITY); assert_eq!(generated::sub(1.5, 0.5), 1.0); assert_eq!(generated::mul(-0.0, 1.0).to_bits(), (-0.0f64).to_bits()); assert!(generated::div(0.0, 0.0).is_nan()); assert_eq!(generated::div(1.0, 0.0), f64::INFINITY);"), overflow_checks, true);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    Fixture::new("open Core.IO\nlet nan = 0.0f64 / 0.0\nlet infinity = 1.0f32 / 0.0\nlet main = if nan <> nan && not (nan < 0.0) && not (nan >= 0.0) && infinity > 1.0 then print_line \"IEEE floats\" else pure ()")
        .stdout("IEEE floats\n");
}

#[test]
fn rust_consumers_observe_profile_arithmetic_at_every_integer_width() {
    let mut source = String::new();
    let mut checked_assertions = String::new();
    let mut wrapping_assertions = String::new();
    let mut division_assertions = String::new();
    for ty in aremc::numeric::TYPES.into_iter().filter(|ty| !ty.float()) {
        let name = ty.name();
        let rust = ty.rust();
        source.push_str(&format!(
            "pub let add_{rust} (x : {name}) = x + 1\npub let sub_{rust} (x : {name}) = x - 1\npub let mul_{rust} (x : {name}) = x * 2\npub let div_{rust} (x : {name}) y = x / y\n"
        ));
        for (operation, argument, expected) in [
            ("add", "MAX", format!("{rust}::MAX.wrapping_add(1)")),
            ("sub", "MIN", format!("{rust}::MIN.wrapping_sub(1)")),
            ("mul", "MAX", format!("{rust}::MAX.wrapping_mul(2)")),
        ] {
            let call = format!("generated::{operation}_{rust}({rust}::{argument})");
            checked_assertions.push_str(&format!(
                "assert!(std::panic::catch_unwind(|| {call}).is_err());"
            ));
            wrapping_assertions.push_str(&format!("assert_eq!({call}, {expected});"));
        }
        division_assertions.push_str(&format!("assert!(std::panic::catch_unwind(|| generated::div_{rust}(1, 0)).is_err()); assert_eq!(generated::div_{rust}(6, 2), 3);"));
        if ty.signed() {
            source.push_str(&format!("pub let neg_{rust} (x : {name}) = -x\n"));
            checked_assertions.push_str(&format!(
                "assert!(std::panic::catch_unwind(|| generated::neg_{rust}({rust}::MIN)).is_err());"
            ));
            wrapping_assertions.push_str(&format!(
                "assert_eq!(generated::neg_{rust}({rust}::MIN), {rust}::MIN);"
            ));
            division_assertions.push_str(&format!("assert!(std::panic::catch_unwind(|| generated::div_{rust}({rust}::MIN, -1)).is_err());"));
        }
    }
    // The existing Core helper must inherit the same policy as user arithmetic.
    source.push_str("pub let magnitude (x : I32) = abs x");
    checked_assertions
        .push_str("assert!(std::panic::catch_unwind(|| generated::magnitude(i32::MIN)).is_err());");
    wrapping_assertions.push_str("assert_eq!(generated::magnitude(i32::MIN), i32::MIN);");
    for optimized in [false, true] {
        for overflow_checks in [false, true] {
            let assertions = format!(
                "{}{}",
                if overflow_checks {
                    &checked_assertions
                } else {
                    &wrapping_assertions
                },
                division_assertions
            );
            let output =
                Fixture::new(&source).run_profile(Some(&assertions), overflow_checks, optimized);
            assert!(
                output.status.success(),
                "checks={overflow_checks}, optimized={optimized}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
    }
}

#[test]
fn profile_arithmetic_preserves_operand_order_and_strict_initialization() {
    let source = "open Core.IO\nlet left _ = let ignored = unsafe_perform_io (print_line \"left\") in 255u8\nlet right _ = let ignored = unsafe_perform_io (print_line \"right\") in 1u8\nlet value = left () + right ()\nlet main = if value = 0u8 then print_line \"main\" else pure ()";
    for optimized in [false, true] {
        for overflow_checks in [false, true] {
            let output = Fixture::new(source).run_profile(None, overflow_checks, optimized);
            assert_eq!(output.status.success(), !overflow_checks);
            assert_eq!(
                output.stdout,
                if overflow_checks {
                    b"left\nright\n".as_slice()
                } else {
                    b"left\nright\nmain\n".as_slice()
                }
            );
        }
    }
}

#[test]
fn overflow_example_runs_under_both_rust_configurations() {
    for overflow_checks in [false, true] {
        let output = Fixture::new(include_str!("../../../examples/Overflow.arem")).run_profile(
            None,
            overflow_checks,
            true,
        );
        assert_eq!(output.status.success(), !overflow_checks);
        assert_eq!(
            output.stdout,
            if overflow_checks {
                b"Incrementing 255u8\n".as_slice()
            } else {
                b"Incrementing 255u8\nWrapped to 0u8\n".as_slice()
            }
        );
    }
}

#[test]
fn arithmetic_stays_deferred_and_overflow_panics_are_not_io_exceptions() {
    let source = "open Core.IO\nlet unused = defer (fun once _ -> 1u8 / 0)\nlet action = defer (fun once _ -> let ignored = 255u8 + 1 in ())\nlet announced = unsafe_perform_io (print_line \"constructed\")\nlet main = catch (let* _ = action in print_line \"done\") (fun (error : IoError) -> print_line \"caught\")";
    for overflow_checks in [false, true] {
        let output = Fixture::new(source).run_profile(None, overflow_checks, true);
        assert_eq!(
            output.status.success(),
            !overflow_checks,
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            output.stdout,
            if overflow_checks {
                b"constructed\n".as_slice()
            } else {
                b"constructed\ndone\n".as_slice()
            }
        );
    }
}

#[test]
fn numeric_patterns_infer_subject_types_and_use_float_equality() {
    assert_eq!(
        types(
            "let f : U8 -> I32 = fun x -> match x with | 255 -> 1 | _ -> 0\nlet g (x : F32) = match x with | 1e0 -> true | _ -> false"
        ),
        ["U8 -> I32", "F32 -> Bool"]
    );
    for source in [
        "let f (x : U8) = match x with | 256 -> 0 | _ -> 1",
        "let f (x : I8) = match x with | -129 -> 0 | _ -> 1",
    ] {
        rejects(source, "out of range");
    }
    for source in [
        "let f x = match x with | 1.0f32 -> 0 | 1e0 -> 1 | _ -> 2",
        "let f x = match x with | -0.0f64 -> 0 | 0.0 -> 1 | _ -> 2",
    ] {
        rejects(source, "unreachable match arm");
    }
    Fixture::new("open Core.IO\nlet f value = match value with | 1.5f32 -> \"float\" | _ -> \"other\"\nlet g value = match value with | -9223372036854775808i64 -> \"minimum\" | _ -> \"other\"\nlet main = let* _ = print_line (f 1.5) in print_line (g (-9223372036854775808i64))")
        .stdout("float\nminimum\n");
}

#[test]
fn numeric_types_survive_imports_recursion_closures_and_foreign_calls() {
    let mut fixture = Fixture::new(
        "open Core.IO\nopen Library\nforeign identity : U64 -> IO<U64> = rust \"std::convert::identity\"\nlet main = let* value = identity 18446744073709551615u64 in if value = 18446744073709551615u64 && count 4u8 = 0u8 then print_line (make 1.0f32 2u8) else pure ()",
    );
    fixture.write("Library.arem", "pub let rec count (x : U8) = if x = 0 then x else count (x - 1)\npub let make (value : F32) = let rec loop (n : U8) = if n = 0 then (if value = 1.0 then \"captures\" else \"wrong\") else loop (n - 1) in loop");
    fixture.stdout("captures\n");
}

#[test]
fn out_of_range_cli_diagnostics_never_create_output() {
    let fixture = Fixture::new("open Core.IO\nlet too_large = 256u8\nlet main = pure ()");
    let output = Command::new(env!("CARGO_BIN_EXE_aremc"))
        .args(["--emit-rust-bin", "-o"])
        .arg(fixture.root.join("must-not-exist.rs"))
        .arg(fixture.root.join("Main.arem"))
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    assert!(!fixture.root.join("must-not-exist.rs").exists());
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("Main.arem:2:17: error: numeric literal is out of range for U8")
    );
}

#[test]
fn every_numeric_literal_emits_the_exact_native_rust_type() {
    let cases = [
        ("U64", "18446744073709551615u64", "u64::MAX"),
        ("U32", "4294967295u32", "u32::MAX"),
        ("U16", "65535u16", "u16::MAX"),
        ("U8", "255u8", "u8::MAX"),
        ("I64", "-9223372036854775808i64", "i64::MIN"),
        ("I32", "-2147483648i32", "i32::MIN"),
        ("I16", "-32768i16", "i16::MIN"),
        ("I8", "-128i8", "i8::MIN"),
        ("F64", "1.7976931348623157e308f64", "f64::MAX"),
        ("F32", "3.4028235e38f32", "f32::MAX"),
    ];
    let mut source = String::new();
    let mut assertions = String::new();
    for (index, (ty, literal, expected)) in cases.into_iter().enumerate() {
        source.push_str(&format!(
            "pub let value_{index} (_ : Unit) : {ty} = {literal}\n"
        ));
        assertions.push_str(&format!(
            "let result: {} = generated::value_{index}(()); assert_eq!(result, {expected});",
            ty.to_lowercase()
        ));
    }
    let output = Fixture::new(&source).run(Some(&assertions));
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn suffix_tokens_preserve_byte_spans_and_literal_kinds() {
    let source = "1u64 1.0f64 1e-2f32";
    let tokens = aremc::lexer::lex(source).unwrap();
    assert_eq!(tokens.len(), 3);
    for (token, spelling) in tokens.iter().zip(["1u64", "1.0f64", "1e-2f32"]) {
        assert_eq!(&source[token.span.start..token.span.end], spelling);
        assert!(matches!(token.kind, aremc::lexer::TokenKind::Number(_)));
    }
}

#[test]
fn defaults_are_fixed_at_module_boundaries_and_literal_constraints_do_not_generalize() {
    let mut fixture = Fixture::new("open Library\nlet value : U8 = number");
    fixture.write("Library.arem", "pub let number = 1");
    let error = aremc::project::check_file(&fixture.root.join("Main.arem"), None).unwrap_err();
    assert!(error.to_string().contains("type mismatch"));
    assert_eq!(
        types("let add x y = x + y\nlet first = add 1u8 2u8\nlet second = add 1i32 2i32"),
        ["'a -> 'b -> Core.Ops.Add.Output<'a, 'b>", "U8", "I32"]
    );
    rejects(
        "let f (x : F32) = match x with | 1.0 -> 0 | 1.00000001 -> 1 | _ -> 2",
        "unreachable match arm",
    );
}

#[test]
fn numeric_example_compiles_and_runs() {
    Fixture::new(include_str!("../../../examples/Numbers.arem"))
        .stdout("Native numeric types work\n");
}
