# Arem Core

`Core` is Arem's allocation-free library, using Rust `core` only. These are
Arem source modules, not a Rust crate named `core`. The compiler bundles them at
build time, so `open Core.Cmp` does not depend on the current directory or an
installed copy of this source tree. Rebuild `aremc` after editing these files.

## Modules

| Import | Available bindings |
| --- | --- |
| `Core` | Namespace root; open child modules explicitly |
| `Core.Bool` | `not`, `and_`, `or_` |
| `Core.Char` | ASCII `to_str` and case conversion, Unicode classification, code-point conversion, and inline UTF-8 encoding |
| `Core.Function` | `identity`, `apply`, `apply_once`, `compose`, `compose_once`, `constant`, `constant_ref`, `flip` |
| `Core.Cmp` | Generic consuming `min`, `max` through Rust Ord (no floats) |
| `Core.Num` | `Signed`, generic `abs` and `signum` for signed integers and floats |
| `Core.Num.Convert` | Lossless `convert` and checked `try_convert` for primitive numeric types |
| `Core.IO` | Portable opaque IO, `defer`, `pure`, `bind`, `map`, `unsafe_perform_io` |
| `Core.Clone` | Explicit cloning through Rust Clone evidence |
| `Core.Ops` | Generic Add/Sub/Mul/Div/Neg bridges |
| `Core.Cmp.PartialOrd` | Borrowed partial comparisons, including floats |
| `Core.Cmp.PartialEq` | Borrowed equality evidence, including IEEE floats |
| `Core.Cmp.Ord` | Consuming total-order min/max; no float evidence |
| `Core.Monad` | Ordinary Monad trait with generic associated Action family |
| `Core.Option` | `Option` (`None`, `Some`), `map`, `and_then`, `unwrap_or`, `unwrap_or_else`, `ok_or_else`, `zip`, `is_some`, `is_none` |
| `Core.Result` | `Result` (`Ok`, `Err`), `map`, `map_err`, `and_then`, `or_else`, `unwrap_or`, `unwrap_or_else`, `is_ok`, `is_err` |
| `Core.Prelude` | Default forwarding bindings for `not`, `min`, `max`, `abs`, `signum` |

`Core.Char.to_str` returns `Some` static `Str` for any ASCII character and
`None` otherwise. `encode_utf8` works for every `Char`, returning an inline
`Utf8` value (`One`, `Two`, `Three`, or `Four`) with exactly its encoded bytes.
`len_utf8` reports that width. `from_u32` validates Unicode scalar values;
`to_u32` returns the code point. All these functions are pure and allocation-free.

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
require `open Std.IO`. Core cannot import Alloc or Std. `Alloc.List` contains
the boxed linked list; `Alloc.String` provides owned String trait evidence.
`--emit-rust --no-std --bundled Core.IO` emits an inline-thunk API that needs
neither alloc nor std. Hosted executable closure boxing is a separate lowering
choice. See [no_std support](../../docs/no-std.md).

The old lowercase Arem paths are not aliases. Use `Core.Cmp`, not `core.cmp` or
`Core.cmp`. Rust's own crate name `core` is unchanged. The documentation option
remains spelled `--core`, with PascalCase module names as its argument.

Compiler-known primitive/effect type constructors remain available without
opening the value prelude. Their arities and initial native Rust mappings live
in the compiler's shared standard-library catalog. IO values are constructed
through `Core.IO`; `IOVar` and `MVar` still have no operations. `Core.IO.map`
consumes an action and a callable, running the callable once on the action's
result. Constructing or dropping the mapped action does neither.

These modules are checked through the ordinary compiler pipeline. Core.IO's
Arem functions are ordinary source definitions using opaque types and matching.
The portable Rust ABI exposes a thunk type parameter so Rust callers can store
actions inline.
Its implementation is `impl<'a> Monad for IO<'a>`, with no separate marker type.

Option is an ordinary generic algebraic type; Core.Result maps to native
Rust `core::result::Result`. Both require explicit opens. Their types
and helpers support library emission when their callbacks use the supported
[native Fn/FnOnce parameter contracts](../../docs/library-callables.md).
First-class callable results/data still need the executable backend.
Select their type and constructors independently:
`open Core.Result (Result, Result (Ok, Err))`. Their `unwrap_or` helpers evaluate
both arguments strictly, even if the fallback is not selected. Use
`unwrap_or_else` to run a consuming callback only on `None` or `Err`. Option
passes `()` to its fallback, while Result passes the error. `Option.ok_or_else`
constructs an error only on `None`; `Result.or_else` can recover with a new
value or change the error type. `Option.zip` consumes both inputs and returns
`Some (left, right)` only when both are present.

Both implement `Core.Monad.Monad`. Use `let*` with an `Option` to continue
only on `Some`, or with a `Result` to continue only on `Ok`. A `Result`
chain preserves the error type and returns the first `Err` unchanged.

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
executes it. Fallible effects return `IO<Result<T, E>>`. See
[the IO/foreign subset](../../docs/ffi.md). Concurrency and
general trait constraints remain deferred.

Operator syntax automatically loads its ordinary Core trait contracts without
opening their names. Arithmetic infers independent operands and associated
outputs; comparisons infer PartialOrd/PartialEq, not total Ord/Eq. No Clone/Copy
bound is silently inserted. See [operator contracts](../../docs/operators.md).

Both native backends support `U64`/`U32`/`U16`/`U8`,
`I64`/`I32`/`I16`/`I8`, and `F64`/`F32`, with Rust-style literals such as
`1u64` and `1.0f64`. Contextual literals default to I32/F64 if unresolved; `Int`
has been removed. Integer arithmetic follows Rust's overflow-check configuration;
floats use native IEEE arithmetic/partial comparisons. Core.Num helpers use
[Signed](../../docs/numeric-traits.md#signed-magnitude-and-sign): `abs` of a
signed minimum panics with overflow checks enabled and wraps to itself with
checks disabled. Core.Cmp min/max are [Ord-generic](../../docs/comparison.md),
including consuming Prelude forwards. Broader generic numeric APIs remain deferred; see
[the numeric roadmap](../../docs/roadmap.md#fixed-width-numbers-and-trait-generic-math).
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

Add new modules under `src/`; the compiler discovers them when it is rebuilt.
Unrecognized `Core` imports never fall back to user source directories.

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
