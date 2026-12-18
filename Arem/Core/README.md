# Arem Core

`Core` is Arem's portable core+alloc library, with a Rust-inspired organization. These are
Arem source modules, not a Rust crate named `core`. The compiler bundles them at
build time, so `open Core.Cmp` does not depend on the current directory or an
installed copy of this source tree. Rebuild `aremc` after editing these files.

## Initial modules

| Import | Available bindings |
| --- | --- |
| `Core` | Root module; no values yet |
| `Core.Bool` | `not`, `and_`, `or_` |
| `Core.Function` | `identity`, `apply`, `apply_once`, `compose`, `compose_once`, `constant`, `constant_ref`, `flip` |
| `Core.List` | Product-backed linked `List` (`Nil`, `Cons`), `empty`, `singleton`, `cons`, `is_empty`, `length`, `reverse` |
| `Core.Cmp` | Generic consuming `min`, `max` through Rust Ord (no floats) |
| `Core.Num` | `abs`, `signum` (currently `I32`-specific) |
| `Core.IO` | Portable opaque IO, `defer`, `pure`, `bind`, `catch`, `unsafe_perform_io` |
| `Core.Clone` | Explicit cloning through Rust Clone evidence |
| `Core.Ops` | Generic Add/Sub/Mul/Div/Neg bridges |
| `Core.Cmp.PartialOrd` | Borrowed partial comparisons, including floats |
| `Core.Cmp.PartialEq` | Borrowed equality evidence, including IEEE floats |
| `Core.Cmp.Ord` | Consuming total-order min/max; no float evidence |
| `Core.Monad` | Ordinary Monad trait with generic associated Action family |
| `Core.Option` | `Option` (`None`, `Some`), `map`, `and_then`, `unwrap_or`, `is_some`, `is_none` |
| `Core.Result` | `Result` (`Ok`, `Err`), `map`, `map_err`, `and_then`, `unwrap_or`, `is_ok`, `is_err` |
| `Core.Prelude` | Default forwarding bindings for `not`, `min`, `max`, `abs`, `signum` |

```ocaml
pub let bounded_magnitude x limit = min (abs x) limit
```

`Core.Prelude` is implicitly opened in every module. A leading
`unopen Core.Prelude` disables that import for the whole file; a subsequent
explicit `open Core.Prelude` can restore it. Core's bootstrap sources use the
same directive to avoid import cycles, with no compiler exemption. Other
qualified calls still require opening their modules. The exact PascalCase
`Core` prefix is reserved: local
files cannot replace it, and unknown standard modules are errors rather than
fallbacks to project files. `open rust core...` remains a separate foreign import
and is not implemented.

Prelude opens `Core.IO` internally. Opens do not re-export names: programs still
use `open Core.IO` for IO types and operations. Hosted printing and `IoError`
now require `open Std.IO`; Core never imports Std or maps declarations to Rust
`std`. `--emit-rust --no-std` supports native data and generic callback parameters,
using alloc for live String code, recursive layouts, and loaded String evidence.
First-class callable layouts and IO library ABI support remain unfinished;
see [no_std support](../../docs/no-std.md).

The old lowercase Arem paths are not aliases. Use `Core.Cmp`, not `core.cmp` or
`Core.cmp`. Rust's own crate name `core` is unchanged. The documentation option
remains spelled `--core`, with PascalCase module names as its argument.

Compiler-known primitive/effect type constructors remain available without
opening the value prelude. Their arities and initial native Rust mappings live
in the compiler's shared standard-library catalog. IO values are constructed
through `Core.IO`; `IOVar` and `MVar` still have no operations.

These modules are checked through the ordinary compiler pipeline. `Core.IO` has
no private injected primitives or exclusive privileges: IO, pure, bind, and the
unsafe runner are ordinary Arem definitions using general opaque types and
matching. Its Rust support is declared using the same foreign mechanism available
to every project library. IO requires `--emit-rust-bin` for execution.
Its implementation is `impl<'a> Monad for IO<'a>`, with no separate marker type.

Option and Result are ordinary generic algebraic types, not special builtins or
automatic Rust standard-type mappings. They require explicit opens. Their types
and helpers support library emission when their callbacks use the supported
[native Fn/FnOnce parameter contracts](../../docs/library-callables.md).
First-class callable results/data still need the executable backend.
Select their type and constructors independently:
`open Core.Result (Result, Result (Ok, Err))`. Their `unwrap_or` helpers evaluate
both arguments strictly, even if the fallback is not selected.

`Core.Function` is explicitly opened, not implicitly added to Prelude. It provides
ordinary source-defined higher-order combinators with reusable arrow callbacks
and explicit consuming stages where captures must move. `compose` produces a
reusable composition, but its intermediate partial is consuming; `constant`
returns an owned value once, while `constant_ref` is reusable over a shared
reference. Fully applied helpers also emit as native callback-based Rust-library
functions, without requiring alloc for the callback representation itself.
See [function combinators](../../docs/function.md) and
[the runnable example](../../examples/Function.arem).

Module declarations are private unless marked `pub`. A public nonopaque type
exports all its constructors; a public opaque type does not. This policy applies to
Core's functions, types, traits, and foreign declarations too.

`let* value = action in body` is sugar for the standard Monad trait's generic bind,
not a user-defined operator. Source-defined project instances work too. Creating
an action never performs its effects; main or an explicit unsafe_perform_io call
executes it. Typed `catch` recovers from declared Rust Result failures; Rust panics
are not converted. See [the IO/foreign subset](../docs/ffi.md). Concurrency and
general trait constraints remain deferred.

Operator syntax automatically loads its ordinary Core trait contracts without
opening their names. Arithmetic infers independent operands and associated
outputs; comparisons infer PartialOrd/PartialEq, not total Ord/Eq. No Clone/Copy
bound is silently inserted. See [operator contracts](../../docs/operators.md).

Both native backends support `U64`/`U32`/`U16`/`U8`,
`I64`/`I32`/`I16`/`I8`, and `F64`/`F32`, with Rust-style literals such as
`1u64` and `1.0f64`. Contextual literals default to I32/F64 if unresolved; `Int`
has been removed. Integer arithmetic follows Rust's overflow-check configuration;
floats use native IEEE arithmetic/partial comparisons. Core.Num helpers currently
take I32: `abs` of `i32::MIN` panics with overflow checks enabled and wraps to
`i32::MIN` with checks disabled. Standard-library math functions are intended to become generic
using Rust traits and appropriate per-operation bounds, rather than remaining
`I32`-specific. Core.Cmp min/max are already [Ord-generic](../../docs/comparison.md),
including consuming Prelude forwards. Broader generic numeric APIs remain deferred; see
[the numeric roadmap](../docs/roadmap.md#fixed-width-numbers-and-trait-generic-math).
Function arguments are strict, so `and_` and `or_` do not provide short-circuit
argument evaluation; use the `&&` and `||` operators for that.

Generate documentation from the bundled module, without locating its source file:

```sh
cargo run -p aremdoc -- --core Core.Cmp --output target/aremdoc-core-cmp
```

Add `--infer` to include checked signatures and trait constraints. The selected
module and its dependencies are checked directly from the bundled sources, with
canonical `Core.*` type identities; no code is executed.

Declaration documentation includes native traits, Rust bridges, associated types,
implementations, and foreign functions. Opaque constructors and private fields of
opaque records remain hidden. See [documentation behavior](../../docs/documentation.md).

New source modules must be added to `bin/aremc/src/stdlib.rs` to be bundled.
Only registered modules are exposed; unrecognized `Core` imports never fall back
to user source directories.

The initial Rust backend emits only functions transitively needed by the entry
module's public exports. Importing `Core.Prelude` does not force emission of every
prelude function. Sources are still checked before this reachability pass; this
is not yet whole-program specialization or constant-folding-based elimination.

## Planned scope

This is the standard-library foundation, not Rust API parity. Native traits and
generic lowering are needed before trait-based `Clone`, `Copy`, `Eq`, `Ord`,
operators, conversions, and iterators can be implemented faithfully. Algebraic
types and structural exhaustive matching (including nested patterns, literals,
and guards) support `Option` and `Result`. Direct regular recursive types and a first linked-list
module are now supported; see [generic and recursive data](../../docs/library-data.md).
Formatting, strings, concurrency, and broader `IO`, `IOVar`, and `MVar` APIs will
follow their compiler/runtime support. No mutable or foreign effects are exposed
as trusted pure wrappers in the meantime.
