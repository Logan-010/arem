# Generic numeric traits: approved design and implementation stages

This is a staged design, not a claim that generic numeric traits already work.
The first stage adds binding-header syntax and preserves it in documentation.
Primitive arithmetic now follows the approved Rust-profile overflow policy.
The [ordinary static trait slice](traits.md) now supports `Self`, associated types,
checked concrete implementations, and trait-qualified executable dispatch.
The checker now infers ordinary trait predicates and enforces complete explicit
generic headers, including unbounded universal parameters. Qualified associated
projections use `Combine.Output<'a>`, with Self as the first argument.
Generic trait-method executable specialization and explicit pure Rust bridges now
work. `Core.Ops`, `Core.Clone`, `Core.Cmp.PartialOrd`, and `Core.Cmp.Ord` provide
initial bridge APIs. [Operator syntax](operators.md) now infers ordinary
arithmetic/comparison predicates and associated outputs. `Core.Num.Signed`
and `Core.Cmp.Ord.Ord` provide the capabilities used by the generic helpers.

## Approved direction

- Implement ordering and arithmetic, not ordering alone.
- Use inline Rust-style bounds with Arem type variables, for example:

  ```ocaml
  pub let min<'a: Ord> (left : 'a) (right : 'a) : 'a =
    if left <= right then left else right
  ```

- Multiple bounds use `+`; qualified bounds use Arem module paths:
  `let helper<'a: Core.Cmp.Ord + Clone> ...`. These names are illustrative;
   use `Core.Cmp.Ord.Ord` and `Core.Clone.Clone` for the current qualified traits.
- Infer and generalize trait constraints for unannotated operator functions.
  For example, `let lesser x y = x < y` should become constrained-polymorphic,
  rather than defaulting its parameters to `I32`. Literal defaulting remains
  available when numeric literal types are otherwise unresolved.
- Declare arithmetic traits in Core as bridges to Rust arithmetic traits, not
  an independent checked-arithmetic hierarchy. Rust-associated outputs and
  interoperability must be represented faithfully, not erased into runtime
  numeric values.
- **Implemented integer overflow policy:** use Rust's profile-dependent
  operator behavior rather than always-checked arithmetic. Overflow checks are
  controlled by the Rust build configuration; disabling them permits wrapping
  addition, subtraction, multiplication, and negation. Division by zero and
  signed minimum divided by minus one still panic. Literal range checking is
  unaffected. Custom Rust trait implementations retain their own behavior.
- Provide independent Zero and One identity capabilities and use a
  signed-number capability for `abs`/`signum`.
  These signed helpers should accept signed integers and floats, not unsigned
  integers. Floats follow Rust's inherent methods: `abs` clears the sign bit,
  and `signum` returns positive/negative one even for positive/negative zero,
  and NaN for NaN. IEEE arithmetic remains native.
- Keep total and partial ordering distinct: Rust floats do not implement `Ord`.
  An `Ord`-bounded min/max must not accept floats merely because they support
  `<` and `<=`.

## Current behavior versus target

Ordinary trait-method and operator predicates are inferred. Operand-only functions
such as `let add x y = x + y` are constrained-polymorphic, retaining independent
operand types and an associated result. Literal-driven primitive functions still
use contextual widths and I32/F64 defaults; generic literal conversions remain
separate work. Core.Cmp and Prelude min/max now use Ord with consuming second
stages; Core.Num and Prelude `abs`/`signum` now infer `Core.Num.Signed`.
Both backends emit native Rust arithmetic
trait calls (`core::ops::Add::add`, `Sub::sub`, `Mul::mul`, `Div::div`, and
`Neg::neg`). For primitive integers these inherit Rust's overflow-check setting;
floats retain IEEE behavior. Inference uses the ordinary source-defined Core
bridges, also loading and checking their implementation evidence.

## Additive and multiplicative identities

`Core.Num.Zero` and `Core.Num.One` are independent traits. `zero ()` and
`one ()` use the result type to select an implementation:

```ocaml
open Core.Num (Zero, One, zero, one)

let start<'a: Zero> (_ : Unit) : 'a = zero ()
let unit_factor : F32 = one ()
let initial_count : U64 = start ()
```

All ten primitive numeric types implement both traits. Float `zero ()`
returns positive zero. Neither trait requires arithmetic, conversion, or the
other identity trait. Supply a result annotation when context does not fix
the type; identity calls do not default like numeric literals.

The generated `no_std` Core.Num library exposes both native Rust traits and
generic functions, such as `zero::<u64>(())`. Rust consumers can implement
either trait for their own types without requiring `Clone`, `Copy`, or `alloc`.

## Explicit conversions

Open `Core.Num.Convert` to use `convert` with Rust's `From` bound or
`try_convert` with Rust's `TryFrom` bound. The argument supplies the source
type; the result context supplies the destination:

```ocaml
open Core.Num.Convert
open Core.Result (Result)

let widened : I64 = convert 42u32
let within_range : Result<U8, TryFromIntError> = try_convert 255i16
let overflow : Result<U8, TryFromIntError> = try_convert 256i16
```

Arem includes `From` evidence for lossless conversions among the fixed-width
integer types, for integer-to-float pairs that represent every source value
exactly, and for float identity and F32-to-F64 widening. `TryFrom` evidence
covers integer pairs where some source values do not fit. Failed conversions
return `Err` with Rust's `core::num::TryFromIntError`. Float narrowing and
float-to-integer casts are outside this API. Use `convert` for bundled
lossless pairs; Arem does not infer Rust's blanket `TryFrom` evidence for them.

Generated `no_std` libraries keep `core::convert::From<Source>` and
`core::convert::TryFrom<Source>` bounds. Rust consumers can use their own
implementations, including custom `TryFrom::Error` types, through the generic
exports. Calls in Arem require checked foreign implementation evidence. These
bridges use Arem's explicit pure foreign trait contract; a Rust trait bound
alone does not make a custom implementation pure.

## Signed magnitude and sign

`open Core.Num (Signed)` makes the capability available for explicit bounds.
`abs` and `signum` infer `'a -> 'a where 'a: Core.Num.Signed`. Signed
integer widths and F32/F64 implement it; unsigned types do not.
Integer `abs` uses native negation when needed: a signed minimum panics with
overflow checks enabled and wraps to itself with checks disabled. Integer
`signum` returns −1, 0, or 1 without negating the input.

Float implementations call Rust's inherent `abs`/`signum` methods.
`abs` clears the sign bit, preserving the remaining bits even for NaN;
`signum` returns NaN for NaN, −1 for negative zero, and 1 for positive zero.
The Core.Num Rust-library export exposes the native `Signed` trait; separate
Rust consumers can implement it for their own types. The emitted Core.Num
library requires neither `alloc` nor `std`.

The arithmetic calls also preserve runtime behavior for literal-only expressions such as
`255u8 + 1`: these compile without suppressing Rust's constant-overflow lints,
then panic or wrap when evaluated according to the Rust compilation setting.
Division traps remain runtime panics. Optimized and unoptimized test builds
explicitly set overflow checks both on and off, independently of optimization.
Separately compiled Rust-library tests use the same overflow configuration in
the generated library and consumer. Mixed-profile cross-crate behavior follows
rustc, including its inlining and monomorphization decisions; Arem does not impose
a separate overflow policy across differently configured Rust crates.

Try [the overflow example](../examples/Overflow.arem) with both configurations:

```sh
cargo run -p aremc -- --emit-rust-bin examples/Overflow.arem -o target/arem_overflow.rs
rustc --edition=2024 -C overflow-checks=on target/arem_overflow.rs -o target/arem_overflow_checked
rustc --edition=2024 -C overflow-checks=off target/arem_overflow.rs -o target/arem_overflow_wrapping
```

Both executables print `Incrementing 255u8` first. The checked build then panics
with nonzero status; the wrapping build prints `Wrapped to 0u8` and succeeds.
As with other compiler examples, the emitted `.rs` output path must be new.

Binding headers accept parameterized trait bounds and associated-output
equalities. For example:

```ocaml
open Core.Ops (Add)
pub let add<'a: Add<'b, Output = 'out>, 'b, 'out>
    (left : 'a) (right : 'b) : 'out =
  left + right
```

Positional type arguments come before the equalities. Equality bindings apply
to non-generic associated types and are checked both when using the bound in a
body and when selecting a concrete implementation. Libraries emit native Rust
bounds; executable specializations keep the implementation's concrete output.
The parameters are checked universally. A trait bound without an output
equality makes no claim that the output is the same as either operand.
Qualified projections remain available, with Self first.

## Implementation sequence

1. Implemented: preserve generic parameters/bounds in the syntax tree and enforce
   their ordinary-trait contracts rather than treating them as comments.
2. Implemented: ordinary static methods, `Self`, multiple associated types, and
   concrete executable dispatch, while preserving the existing Monad path.
3. Implemented in the checker: instantiate, substitute, generalize, and propagate
   ordinary predicates through lets and imports; preserve associated projections.
   Explicit universal parameters cannot specialize to convenient concrete types,
   merge with each other, or acquire undeclared bounds.
4. Initial ordinary Core Rust bridges, trait obligations, duplicate-instance
   checks, and public-interface visibility checks are implemented. Broader
   coherence remains staged work; preserve the IO purity boundary.
5. Ordinary constrained definitions and calls now lower in both native backends.
   Libraries preserve native Rust traits and associated outputs; executables
   specialize them. Generic associated type library APIs remain separate work.
   Operator syntax now infers predicates and preserves associated outputs;
   primitive integers retain the selected profile behavior.
6. Core.Cmp/Prelude min/max are Ord-generic; Core.Num/Prelude abs/signum use
    Signed. Executable and separate Rust-consumer tests cover IEEE edge cases
    and both overflow-check settings.
7. Core.Num Zero and One provide independent result-type bounds in both
   backends, with primitive implementations and native Rust extension points.
8. Core.Num.Convert exports explicit lossless and checked conversions with
   native Rust trait bounds and associated errors.
9. Explicit associated-output equalities are checked in generic binding
   headers and retained in native Rust bounds.

## Still requires design before implementation

- Explicit pure Rust trait bridge syntax, right-hand operand parameters, and the
  initial operator bridge set are implemented.
- Ordinary static trait/impl syntax and trait-qualified concrete method selection
  are implemented. Implementations require the trait in scope, not local trait/type
  ownership, and duplicate instances are rejected across the loaded project.
  Generic targets, supertraits, and how Rust bridges assert purity for arbitrary implementations
  still need design.
  A Rust arithmetic trait bound alone does not guarantee a pure implementation.
- Complete explicit bounds and qualified projection syntax are settled and
  checked. Equality bounds on generic associated types and literal-to-generic
  conversion still require design.
- Public Rust ABI details, borrowing/ownership for comparison methods, and which
  nonnumeric Rust types can satisfy Core ordering/arithmetic capabilities.

These are open questions, not permission to substitute hard-coded numeric type
masks for source-defined traits or to bypass the foreign IO safety contract.
