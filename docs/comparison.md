# Generic total-order min/max

`Core.Cmp.min` and `Core.Cmp.max`, and their default Prelude forwards, use the
ordinary `Core.Cmp.Ord` bridge to Rust `core::cmp::Ord`:

```text
min : 'a -> FnOnce<'a, 'a> where 'a: Core.Cmp.Ord.Ord
max : 'a -> FnOnce<'a, 'a> where 'a: Core.Cmp.Ord.Ord
```

They consume their arguments without cloning. The first stage is reusable; a
partial application captures its left operand and is consuming, including when
that operand happens to be Copy. Prelude preserves the consuming stage instead
of wrapping it in a reusable arrow.

```ocaml
let byte = min 2u8 1u8
let larger : FnOnce<String, String> = max "middle"
let selected = larger "last"
```

The same bindings are available through `open Core.Cmp (min, max)` after opting
out of Prelude. Opens do not re-export the Ord trait name; open `Core.Cmp.Ord`
explicitly when writing an Ord bound. Core evidence covers fixed-width integers,
Bool, Char, and Unit. Open `Alloc.String` for String evidence. Foreign source
types need explicit evidence.

## Ordering contract

- Ordering is total Ord, not PartialOrd. Floats are rejected; use the existing
  PartialOrd bridge or comparison operators for IEEE comparisons.
- Equal inputs select the **left** value for min and the **right** value for max,
  matching Rust Ord. The old I32-only max implementation selected the left value
  on ties; that distinction becomes observable with generic identity-bearing
  values and now follows the existing Rust bridge consistently.
- Partial construction evaluates its left expression once. Its right expression
  evaluates when supplied, and only then is the comparison performed. No action
  is executed merely because a foreign implementation's evidence is checked.
- Rust trait implementations at a public generic boundary must honor the pure
  bridge contract, just as for explicit pure Rust-trait calls.

## Rust libraries

Fully applied curried helpers expose ordinary positional Rust functions:

```rust
// Generated source API, not a stable binary ABI:
pub fn min<T: core::cmp::Ord>(left: T, right: T) -> T;
pub fn max<T: core::cmp::Ord>(left: T, right: T) -> T;
```

Neither Clone nor Copy is required. This works in hosted and no_std libraries
and with separate Rust consumers implementing Ord for their own non-Copy types.
String implementation evidence requires alloc, as with other loaded String
evidence. First-class callable library exports and library partial-application
ABIs remain separate work; executable partial applications are supported now.

Tests: `bin/aremc/tests/core_cmp.rs` verifies checked signatures, primitive and
owned values, consuming captures, strict argument order, float rejection, CLI
output protection, tie identity, and separate hosted/no_std Rust consumers of
both bundled modules and file-based forwarding functions.
