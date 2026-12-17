# Trait-driven operators

Operators infer ordinary source-defined Core trait predicates. Their contract
modules load automatically, even after `unopen Core.Prelude`, but their value and
trait names are not opened into lexical scope. Open the corresponding module
explicitly to write bounds or qualified method calls.

| Syntax | Inferred trait |
| --- | --- |
| `left + right` | `Core.Ops.Add<'rhs>` |
| `left - right` | `Core.Ops.Sub<'rhs>` |
| `left * right` | `Core.Ops.Mul<'rhs>` |
| `left / right` | `Core.Ops.Div<'rhs>` |
| `-value` | `Core.Ops.Neg` |
| `<`, `>`, `<=`, `>=` | `Core.Cmp.PartialOrd.PartialOrd<'rhs>` |
| `=`, `<>` | `Core.Cmp.PartialEq.PartialEq<'rhs>` |

Arithmetic preserves independent left/right types and the trait's associated
`Output`. It does not require the result to equal either operand:

```ocaml
pub let add left right = left + right
```

Inferred signature:

```text
add : 'a -> 'b -> Core.Ops.Add.Output<'a, 'b> where 'a: Core.Ops.Add<'b>
```

Both native backends use Rust trait arithmetic. Executables specialize checked
uses; Rust libraries preserve generics, native bounds, and associated outputs.
Nested outputs can themselves be operand types, as in `(left + right) * final`.
Source foreign operands require explicit `foreign impl` evidence as usual;
external Rust consumers may instantiate generic exports with their own valid
Rust implementations. The pure bridge remains an explicit trust contract, not
a proof that arbitrary Rust trait implementations are effect-free.

## Literals and annotations

Primitive literals keep their existing contextual widths, range checks, and
module-boundary I32/F64 defaults. Unannotated literal-driven expressions such as
`let increment value = value + 1` retain weak homogeneous primitive inference;
later uses in the same module can select a numeric width before defaulting.
There are no implicit promotions or generic literal-conversion capabilities.

Explicit generic bounds remain universal and may describe a concrete literal
operand without fixing Self:

```ocaml
open Core.Ops (Add)
pub let add_one<'a: Add<I32>> (value : 'a) : Add.Output<'a, I32> = value + 1
```

A primitive numeric output annotation can constrain already numeric/literal
inputs using the known primitive implementation. Arbitrary associated outputs
remain non-injective: a result annotation does not determine an unknown generic
Self or imply an undeclared `Output = Self` equality. Such equalities still need
a future bounds design.

## Ownership, effects, and comparison

Operators evaluate their operands once, left-to-right. Comparisons borrow their
operands; arithmetic uses Rust moves. No Clone/Copy bound or hidden clone is
inserted to make a repeated move compile. For example, generic `value * value`
requires an explicit Copy contract (or a concrete Copy type) for Rust-library
emission. The introductory Math example keeps `square` explicitly I32 while
`add` is genuinely generic. As before, rustc validates ownership after `--check`.

Shared-reference comparison signatures such as `&'a -> &'b -> Bool` infer bounds
on their underlying types, using Rust's shared comparison implementations.
Ordering is PartialOrd, not Ord: float comparisons retain IEEE NaN behavior.
Equality is PartialEq, not Eq; NaN is unequal to itself. Boolean `&&`/`||` still
short-circuit and are not trait-overloaded. Unary `+` remains primitive numeric
identity because Rust has no corresponding operator trait.

Every loaded foreign implementation's evidence is validated even when unused.
Comparison contract modules include String evidence, so they require alloc in
no_std libraries. The implicit Prelude uses ordering and therefore also brings
that evidence; this does not execute comparisons or allocate at runtime.
Scalar/arithmetic-only libraries can opt out of Prelude and remain alloc-free.

See `bin/aremc/tests/operators.rs` for inferred-signature tests, explicit bounds,
literal defaulting, Rust consumers, compiled executables, foreign associated
outputs, ownership failures, IO ordering, and failure-before-output checks.
