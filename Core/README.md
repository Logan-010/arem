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
| `Core.Prelude` | Explicit forwarding bindings for `not`, `min`, `max`, `abs`, `signum` |

```ocaml
open Core.Cmp
open Core.Num

let bounded_magnitude x limit = min (abs x) limit
```

Use `open Core.Prelude` to opt into its unqualified bindings; there is no
automatic prelude yet. Qualifying a call still requires opening that module,
as with project modules. The exact PascalCase `Core` prefix is reserved: local
files cannot replace it, and unknown standard modules are errors rather than
fallbacks to project files. `open rust core...` remains a separate foreign import
and is not implemented.

The old lowercase Arem paths are not aliases. Use `Core.Cmp`, not `core.cmp` or
`Core.cmp`. Rust's own crate name `core` is unchanged. The documentation option
remains spelled `--core`, with PascalCase module names as its argument.

Compiler-known primitive/effect type constructors remain available without
opening the value prelude. Their arities and initial native Rust mappings live
in the compiler's shared standard-library catalog; this does not provide any
effectful operations.

These modules are checked and emitted through the ordinary compiler pipeline.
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
Formatting, strings, concurrency, and Arem's `IO`, `IOVar`, and `MVar` APIs will
follow their compiler/runtime support. No mutable or foreign effects are exposed
as trusted pure wrappers in the meantime.
