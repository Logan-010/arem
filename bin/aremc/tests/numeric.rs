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

    fn run_consumer(
        &mut self,
        checked: &aremc::project::CheckedProject,
        consumer: &str,
        overflow_checks: bool,
    ) -> std::process::Output {
        let rust = aremc::codegen::emit_rust_no_std(checked).unwrap();
        assert!(!rust.contains("extern crate alloc"));
        self.write("generated.rs", &rust);
        self.write("consumer.rs", consumer);
        for (source, extra, output) in [
            (
                "generated.rs",
                ["--crate-type=rlib", "--crate-name=core_num"],
                "libcore_num.rlib",
            ),
            (
                "consumer.rs",
                ["--extern", "core_num=libcore_num.rlib"],
                "program",
            ),
        ] {
            self.files.push(self.root.join(output));
            let compiled = Command::new("rustc")
                .current_dir(&self.root)
                .args(["--edition=2024", "-Dwarnings", "-C"])
                .arg(format!("overflow-checks={overflow_checks}"))
                .arg(source)
                .args(extra)
                .args(["-o", output])
                .output()
                .unwrap();
            assert!(
                compiled.status.success(),
                "{}",
                String::from_utf8_lossy(&compiled.stderr)
            );
        }
        Command::new(self.root.join("program")).output().unwrap()
    }
}

#[test]
fn zero_and_one_infer_independent_result_bounds() {
    let checked =
        aremc::check("open Core.Num\nlet empty unit = zero unit\nlet identity unit = one unit")
            .unwrap();
    assert_eq!(
        checked.bindings[0].to_string(),
        "empty : Unit -> 'a where 'a: Core.Num.Zero"
    );
    assert_eq!(
        checked.bindings[1].to_string(),
        "identity : Unit -> 'a where 'a: Core.Num.One"
    );
    rejects(
        "open Core.Num\nlet invalid<'a: Zero> (_ : Unit) : 'a = one ()",
        "undeclared trait bound",
    );
    rejects(
        "open Core.Num\nlet invalid : Bool = zero ()",
        "no implementation of `Core.Num.Zero` for `Bool`",
    );
}

#[test]
fn zero_and_one_specialize_in_generated_executables() {
    Fixture::new(
        r#"
open Alloc.String (from)
open Core.IO
open Core.Num

type Counter = { value: U32 }
impl Zero for Counter { let zero _ = { value = 0u32 } }
let empty unit = zero unit
let identity<'a: One> (unit : Unit) : 'a = One.one unit

let counter : Counter = empty ()
let signed_zero : I8 = empty ()
let signed_one : I8 = identity ()
let unsigned_zero : U64 = empty ()
let unsigned_one : U64 = identity ()
let float_zero : F32 = empty ()
let float_one : F32 = identity ()
let main =
  if counter.value = 0u32
     && signed_zero = 0i8 && signed_one = 1i8
     && unsigned_zero = 0u64 && unsigned_one = 1u64
     && float_zero = 0.0f32 && float_one = 1.0f32
  then print_line (String.from "identities")
  else pure ()
"#,
    )
    .stdout("identities\n");
}

#[test]
fn separate_rust_consumer_uses_native_zero_and_one_traits() {
    let checked = aremc::project::check_bundled(&["Core".into(), "Num".into()]).unwrap();
    let output = Fixture::new("").run_consumer(
        &checked,
        r#"
use core_num::{One, Zero, one, zero};

struct ZeroOnly(i32);
struct OneOnly(i32);

impl Zero for ZeroOnly {
    fn zero(_: ()) -> Self { Self(0) }
}

impl One for OneOnly {
    fn one(_: ()) -> Self { Self(1) }
}

fn main() {
    assert_eq!(zero::<ZeroOnly>(()).0, 0);
    assert_eq!(one::<OneOnly>(()).0, 1);

    macro_rules! integer_identities {
        ($($ty:ty),*) => {$(
            assert_eq!(zero::<$ty>(()), 0);
            assert_eq!(one::<$ty>(()), 1);
        )*};
    }
    integer_identities!(i8, i16, i32, i64, u8, u16, u32, u64);
    assert_eq!(zero::<f32>(()).to_bits(), 0.0f32.to_bits());
    assert_eq!(zero::<f64>(()).to_bits(), 0.0f64.to_bits());
    assert_eq!(one::<f32>(()).to_bits(), 1.0f32.to_bits());
    assert_eq!(one::<f64>(()).to_bits(), 1.0f64.to_bits());
}
"#,
        false,
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn numeric_conversions_execute_with_native_integer_errors() {
    Fixture::new(
        r#"
open Alloc.String (from)
open Core.IO
open Core.Result (Result, Ok, Err)
open Core.Num.Convert

let widen value = convert value
let checked value = try_convert value
let signed : I64 = widen 4_294_967_295u32
let float : F64 = widen 4_294_967_295u32
let within_range : Result<U8, TryFromIntError> = checked 255i16
let overflow : Result<U8, TryFromIntError> = checked 256i16
let negative : Result<U64, TryFromIntError> = checked (-1i8)
let main =
  match within_range with
  | Err _ -> pure ()
  | Ok value ->
    match overflow with
    | Ok _ -> pure ()
    | Err _ ->
      match negative with
      | Ok _ -> pure ()
      | Err _ ->
        if value = 255u8 && signed = 4_294_967_295i64 && float = 4_294_967_295.0f64
        then print_line (String.from "converted")
        else pure ()
"#,
    )
    .stdout("converted\n");
}

#[test]
fn numeric_conversions_reject_pairs_without_evidence() {
    rejects(
        "open Core.Num.Convert\nlet narrowed : U8 = convert 1u16",
        "no implementation of `Core.Num.Convert.From` for `U8`",
    );
    rejects(
        "open Core.Result (Result)\nopen Core.Num.Convert\n\
         let truncated : Result<I32, TryFromIntError> = try_convert 1.5f64",
        "no implementation of `Core.Num.Convert.TryFrom` for `I32`",
    );
}

#[test]
fn separate_rust_consumer_uses_native_numeric_conversion_bounds() {
    let checked =
        aremc::project::check_bundled(&["Core".into(), "Num".into(), "Convert".into()]).unwrap();
    let output = Fixture::new("").run_consumer(
        &checked,
        r#"
use core_num::{TryFromIntError, convert, try_convert};

struct Source(u16);
struct Wide(u32);
struct Small(u8);

impl From<Source> for Wide {
    fn from(value: Source) -> Self { Self(u32::from(value.0)) }
}

impl TryFrom<Source> for Small {
    type Error = &'static str;
    fn try_from(value: Source) -> Result<Self, Self::Error> {
        u8::try_from(value.0).map(Self).map_err(|_| "too large")
    }
}

fn main() {
    let widened: i64 = convert(u32::MAX);
    assert_eq!(widened, i64::from(u32::MAX));
    let converted: Result<u8, TryFromIntError> = try_convert(255i16);
    assert_eq!(converted, Ok(255));
    let overflow: Result<u8, TryFromIntError> = try_convert(256i16);
    assert_eq!(overflow, u8::try_from(256i16));

    let wide: Wide = convert(Source(42));
    assert_eq!(wide.0, 42);
    let result: Result<Small, &str> = try_convert(Source(42));
    assert_eq!(result.map(|small| small.0), Ok(42));
    let result: Result<Small, &str> = try_convert(Source(256));
    assert_eq!(result.err(), Some("too large"));
}
"#,
        false,
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn signed_helpers_generalize_through_prelude_without_accepting_unsigned_types() {
    let checked = aremc::check(
        "let magnitude value = abs value\nlet sign value = signum value\n\
         let small : I8 = abs (-3)\nlet wide = signum (-3i64)\nlet float = abs (-3.0)",
    )
    .unwrap();
    assert_eq!(
        checked.bindings[0].to_string(),
        "magnitude : 'a -> 'a where 'a: Core.Num.Signed"
    );
    assert_eq!(
        checked.bindings[1].to_string(),
        "sign : 'a -> 'a where 'a: Core.Num.Signed"
    );
    assert_eq!(
        checked.bindings[2..]
            .iter()
            .map(|b| b.ty.to_string())
            .collect::<Vec<_>>(),
        ["I8", "I64", "F64"]
    );
    rejects(
        "let invalid = abs 1u8",
        "no implementation of `Core.Num.Signed` for `U8`",
    );
    rejects(
        "let invalid = signum 1u64",
        "no implementation of `Core.Num.Signed` for `U64`",
    );
    rejects(
        "let invalid<'a> (value : 'a) = abs value",
        "undeclared trait bound",
    );
    assert!(
        aremc::check(
            "open Core.Num (Signed)\nlet magnitude<'a: Signed> (value : 'a) : 'a = abs value"
        )
        .is_ok()
    );
}

#[test]
fn pure_foreign_scalar_contracts_keep_ordinary_foreign_calls_in_io() {
    rejects(
        "foreign bits : F32 -> U32 = rust \"core::primitive::f32::to_bits\"",
        "must return the ordinary Core.IO.IO",
    );
    rejects(
        "open Core.IO\npure foreign bits : F32 -> IO<U32> = rust \"core::primitive::f32::to_bits\"",
        "one concrete argument",
    );
    rejects(
        "pure foreign identity : 'a -> 'a = rust \"core::convert::identity\"",
        "one concrete argument",
    );
    rejects("pure foreign impl Signed for I32 {}", "declare purity on");
    let output = Fixture::new(
        "pub pure foreign bits : F32 -> U32 = rust \"core::primitive::f32::to_bits\"\n\
         pure foreign default_float : Unit -> F32 = rust \"core::primitive::f32::default\"\n\
         pub let default_value (observe : Unit -> Unit) = default_float (observe ())",
    )
    .run(Some(
        "let called = std::cell::Cell::new(false); \
         assert_eq!(generated::default_value(|()| called.set(true)), 0.0); \
         assert!(called.get()); assert_eq!(generated::bits(-0.0), (-0.0f32).to_bits());",
    ));
    assert!(output.status.success());
}

#[test]
fn signed_helpers_execute_with_native_float_bits_and_each_integer_width() {
    Fixture::new(
        r#"
open Alloc.String (from)
open Core.IO
pure foreign bits_f32 : F32 -> U32 = rust "core::primitive::f32::to_bits"
pure foreign bits_f64 : F64 -> U64 = rust "core::primitive::f64::to_bits"
pure foreign from_f32 : U32 -> F32 = rust "core::primitive::f32::from_bits"
pure foreign from_f64 : U64 -> F64 = rust "core::primitive::f64::from_bits"
let magnitude value = abs value
let sign value = signum value
let nan32 = from_f32 4_290_773_058u32
let nan64 = from_f64 18_444_492_273_895_866_434u64
let negative_nan32 = sign nan32
let negative_nan64 = sign nan64
let main =
  if magnitude (-3i8) = 3i8 && magnitude (-4i16) = 4i16
     && magnitude (-5i32) = 5i32 && magnitude (-6i64) = 6i64
     && sign (-128i8) = -1i8 && sign 0i16 = 0i16 && sign 4i64 = 1i64
     && bits_f32 (magnitude (-0.0f32)) = 0u32
     && bits_f64 (magnitude (-0.0f64)) = 0u64
     && bits_f32 (magnitude nan32) = 2_143_289_410u32
     && bits_f64 (magnitude nan64) = 9_221_120_237_041_090_626u64
     && sign (-0.0f32) = -1.0f32 && sign 0.0f32 = 1.0f32
     && sign (-0.0f64) = -1.0f64 && sign 0.0f64 = 1.0f64
     && negative_nan32 <> negative_nan32 && negative_nan64 <> negative_nan64
  then print_line (String.from "signed")
  else pure ()
"#,
    )
    .stdout("signed\n");
}

#[test]
fn separate_rust_consumers_use_signed_trait_bounds_and_primitive_semantics() {
    let checked = aremc::project::check_bundled(&["Core".into(), "Num".into()]).unwrap();
    for checks in [false, true] {
        let output = Fixture::new("").run_consumer(&checked, r#"
struct Foreign(i32);
impl core_num::Signed for Foreign {
    fn abs(value: Self) -> Self { Self(value.0.abs()) }
    fn signum(value: Self) -> Self { Self(value.0.signum()) }
}

macro_rules! integer {
    ($ty:ty) => {{
        assert_eq!(core_num::abs(-42 as $ty), 42 as $ty);
        assert_eq!(core_num::signum(<$ty>::MIN), -1 as $ty);
        assert_eq!(core_num::signum(0 as $ty), 0 as $ty);
        assert_eq!(core_num::signum(<$ty>::MAX), 1 as $ty);
        let minimum = std::hint::black_box(<$ty>::MIN);
        if let Ok(result) = std::panic::catch_unwind(|| core_num::abs(minimum)) {
            assert_eq!(result, <$ty>::MIN);
            println!("wrap");
        } else {
            println!("panic");
        }
    }};
}

macro_rules! float {
    ($ty:ty, $bits:expr) => {{
        for value in [0.0 as $ty, -0.0, 2.0, -2.0, <$ty>::INFINITY, <$ty>::NEG_INFINITY, <$ty>::from_bits($bits)] {
            assert_eq!(core_num::abs(value).to_bits(), value.abs().to_bits());
            let actual = core_num::signum(value);
            if value.is_nan() { assert!(actual.is_nan()); }
            else { assert_eq!(actual.to_bits(), value.signum().to_bits()); }
        }
    }};
}

fn main() {
    integer!(i8);
    integer!(i16);
    integer!(i32);
    integer!(i64);
    float!(f32, 0xffc0_0042);
    float!(f64, 0xfff8_0000_0000_0042);
    assert_eq!(core_num::abs(Foreign(-42)).0, 42);
    assert_eq!(core_num::signum(Foreign(-42)).0, -1);
}
"#, checks);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            if checks {
                "panic\n".repeat(4)
            } else {
                "wrap\n".repeat(4)
            }
        );
    }
}

#[test]
fn executable_signed_minima_follow_the_rust_overflow_profile() {
    for (ty, minimum) in [
        ("i8", "-128"),
        ("i16", "-32768"),
        ("i32", "-2147483648"),
        ("i64", "-9223372036854775808"),
    ] {
        let source = format!(
            "open Alloc.String (from)\nopen Core.IO\nlet value = abs ({minimum}{ty})\nlet main = if value = {minimum}{ty} then print_line (String.from \"wrapped\") else pure ()"
        );
        for checks in [false, true] {
            let output = Fixture::new(&source).run_profile(None, checks, false);
            assert_eq!(
                output.status.success(),
                !checks,
                "{ty}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            if checks {
                assert!(String::from_utf8_lossy(&output.stderr).contains("overflow"));
            } else {
                assert_eq!(output.stdout, b"wrapped\n");
            }
        }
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
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nlet x : U64 = 18446744073709551615u64\nlet y : I64 = -9223372036854775808i64\nlet main = if x > 1 && y < -1 && 1.5f32 + 0.5 = 2.0 && -2.0f64 / 2.0 = -1.0 then print_line (String.from \"native numbers\") else pure ()")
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
                    "open Alloc.String (from)\nopen Core.IO\nlet value = {expression}\nlet main = if value = {wrapped} then print_line (String.from \"wrapped\") else print_line (String.from \"wrong\")"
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
                    "open Alloc.String (from)\nopen Core.IO\nlet failure = {expression}\nlet main = print_line (String.from \"never\")"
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
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nlet nan = 0.0f64 / 0.0\nlet infinity = 1.0f32 / 0.0\nlet main = if nan <> nan && not (nan < 0.0) && not (nan >= 0.0) && infinity > 1.0 then print_line (String.from \"IEEE floats\") else pure ()")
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
    let source = "open Alloc.String (from)\nopen Core.IO\nlet left _ = let ignored = unsafe_perform_io (print_line (String.from \"left\")) in 255u8\nlet right _ = let ignored = unsafe_perform_io (print_line (String.from \"right\")) in 1u8\nlet value = left () + right ()\nlet main = if value = 0u8 then print_line (String.from \"main\") else pure ()";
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
    let source = "open Alloc.String (from)\nopen Core.IO\nlet unused = defer (fun once _ -> 1u8 / 0)\nlet action = defer (fun once _ -> let ignored = 255u8 + 1 in ())\nlet announced = unsafe_perform_io (print_line (String.from \"constructed\"))\nlet main = let* _ = action in print_line (String.from \"done\")";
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
    Fixture::new("open Alloc.String (from)\nopen Core.IO\nlet f value = match value with | 1.5f32 -> (String.from \"float\") | _ -> (String.from \"other\")\nlet g value = match value with | -9223372036854775808i64 -> (String.from \"minimum\") | _ -> (String.from \"other\")\nlet main = let* _ = print_line (f 1.5) in print_line (g (-9223372036854775808i64))")
        .stdout("float\nminimum\n");
}

#[test]
fn numeric_types_survive_imports_recursion_closures_and_foreign_calls() {
    let mut fixture = Fixture::new(
        "open Core.IO\nopen Library\nforeign identity : U64 -> IO<U64> = rust \"std::convert::identity\"\nlet main = let* value = identity 18446744073709551615u64 in if value = 18446744073709551615u64 && count 4u8 = 0u8 then print_line (make 1.0f32 2u8) else pure ()",
    );
    fixture.write("Library.arem", "open Alloc.String (from)\npub let rec count (x : U8) = if x = 0 then x else count (x - 1)\npub let make (value : F32) = let rec loop (n : U8) = if n = 0 then (if value = 1.0 then (String.from \"captures\") else (String.from \"wrong\")) else loop (n - 1) in loop");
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
