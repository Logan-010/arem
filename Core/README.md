# Arem Core

`Core` is Arem's standard library, with a Rust-inspired organization. These are
Arem source modules, not a Rust crate named `core`. The compiler bundles them at
build time, so `open Core.Cmp` does not depend on the current directory or an
installed copy of this source tree. Rebuild `aremc` after editing these files.

## Initial modules

| Import | Available bindings |
| --- | --- |
| `Core` | Root module; no values yet |
| `Core.Bool` | `not`, `and_`, `or_` |
| `Core.Cmp` | `min`, `max` (currently `Int`-specific) |
| `Core.Num` | `abs`, `signum` (currently `Int`-specific) |
| `Core.IO` | Opaque IO, `defer`, `pure`, `bind`, `catch`, `unsafe_perform_io`, output |
| `Core.Monad` | Ordinary Monad trait with generic associated Action family |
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

Module declarations are private unless marked `pub`. A public nonopaque type
exports its constructor; a public opaque type does not. This policy applies to
Core's functions, types, traits, and foreign declarations too.

`let* value = action in body` is sugar for the standard Monad trait's generic bind,
not a user-defined operator. Source-defined project instances work too. Creating
an action never performs its effects; main or an explicit unsafe_perform_io call
executes it. Typed `catch` recovers from declared Rust Result failures; Rust panics
are not converted. See [the IO/foreign subset](../docs/ffi.md). Concurrency and
general trait constraints remain deferred.

The initial native backend uses checked `i64`: `abs` of `i64::MIN` panics.
Function arguments are strict, so `and_` and `or_` do not provide short-circuit
argument evaluation; use the `&&` and `||` operators for that.

Generate documentation from the bundled module, without locating its source file:

```sh
cargo run -p aremdoc -- --core Core.Cmp --output target/aremdoc-core-cmp
```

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
types and pattern matching are needed for `Option`, `Result`, and collections.
Formatting, strings, concurrency, and broader `IO`, `IOVar`, and `MVar` APIs will
follow their compiler/runtime support. No mutable or foreign effects are exposed
as trusted pure wrappers in the meantime.
