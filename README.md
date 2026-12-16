# Arem

<!--toc:start-->
- [Arem](#arem)
  - [A Rust Extension of Monads - What?](#a-rust-extension-of-monads-what)
  - [A Rust Extension of Monads - Why?](#a-rust-extension-of-monads-why)
  - [A Rust Extension of Monads - How?](#a-rust-extension-of-monads-how)
- [TO-DO](#to-do)
    - [Executable programs](#executable-programs)
    - [Documentation](#documentation)
    - [Standard library](#standard-library)
    - [Type checking](#type-checking)
    - [Rust library emission](#rust-library-emission)
    - [Development](#development)
<!--toc:end-->

## A Rust Extension of Monads - What?

Arem is a purely functional programming language that compiles to, and can directly
interface with, Rust.

## A Rust Extension of Monads - Why?

I love Haskell. I hate the ecosystem and tooling. I love Rust's ecosystem and
tooling but love functional programming.

Therefore, why not combine the two?

## A Rust Extension of Monads - How?

Arem is developed in phases. First starting with language foundations.

Arem derives most of its syntax from OCaml. Simple, effective.

See [TO-DO](#to-do) for more of the how's.

## TO-DO

See [TODO.md](TODO.md) for the phased implementation checklist.

The workspace contains five binary crates under `bin/`:

- `aremc`: compiler/transpiler to Rust.
- `aremgo`: project scaffolding and build tooling.
- `aremfmt`: source formatter.
- `aremlsp`: language server.
- `aremdoc`: HTML API documentation generator.

The compiler can parse and type-check a pure subset across source modules and
emit native Rust libraries for monomorphic, first-order functions. `aremdoc` can
generate documentation for the supported syntax subset; `aremgo`, `aremfmt`, and
`aremlsp` are currently placeholders. An initial typed executable backend supports
reusable, deferred console-output actions and Monad-dispatched `let*`. See
[the language design](docs/language.md) for approved requirements and open questions.

### Executable programs

```ocaml
open Core.IO

let main : IO<Unit> =
  let* _ = print_line "Hello" in
  print_line "Arem"
```

Emit Rust from [this example](examples/Hello.arem), compile it, and run it:

```sh
cargo run -p aremc -- --emit-rust-bin examples/Hello.arem -o target/arem_hello.rs
rustc --edition=2024 target/arem_hello.rs -o target/arem_hello
./target/arem_hello
```

Output files must be new. `--check` and emission never execute actions.
`Core.IO` defines its opaque `IO` wrapper, `pure`, `bind`, `catch`, and
`unsafe_perform_io` in ordinary Arem source, without private compiler privileges.
Actions are reusable and deferred. `let*` is sugar for the standard Monad trait's
generic bind, selected by the action type—not a user-defined operator.

General `foreign` declarations expose Rust operations through IO. Opt-in `throws`
maps Rust Result failures to typed exceptions; `catch` selects a handler by its
parameter type. See [ordinary IO and Rust declarations](docs/ffi.md) and
[the recovery example](examples/Recover.arem). Unhandled errors terminate with a
diagnostic and nonzero status; Rust panics are not converted to IO exceptions.

This backend uses concrete Rust types, typed reference-counted closures, and
use-site specialization of nonrecursive function definitions. It does not use a
boxed-value interpreter. Recursive specialization, polymorphic non-function
values, inferred generic Monad constraints, borrowing, mutable cells, and
concurrency are not implemented. Existing `--emit-rust` remains the separate
first-order Rust library backend.

### Documentation

Arem supports `--` line comments and nested `(* ... *)` block comments. Use
leading `(** ... *)` comments to document a top-level binding:

```ocaml
(** Adds two numbers. *)
let add x y = x + y -- An ordinary comment.
```

Generate documentation for [the example module](examples/Math.arem):

```sh
cargo run -p aremdoc -- examples/Math.arem --output target/aremdoc
```

Open `target/aremdoc/index.html` in a browser. The output directory defaults to
`target/aremdoc`; generation replaces its `index.html` file. Run
`cargo run -p aremdoc -- --help` for usage.

This first version documents one source file, lists its top-level bindings, and
shows explicit annotations and plain-text documentation. Markdown, inferred
types, trait documentation, module discovery, and documentation tests are planned.

### Standard library

[`Core/`](Core/README.md) is Arem's standard library, with PascalCase module names
and a Rust-inspired organization. Its initial pure modules are `Core.Bool`,
`Core.Cmp`, `Core.Num`, and the automatically opened `Core.Prelude`:

```ocaml
pub let bounded_magnitude value limit = min (abs value) limit
```

The compiler bundles these Arem sources, so no local standard-library directory
or runtime source-tree lookup is needed. The PascalCase `Core` namespace is
reserved; project files cannot replace it. Put `unopen Core.Prelude` before other
declarations to disable the implicit prelude for that module. Dependencies have
their own independent opt-outs. Primitive types such as `Int` and `Bool` remain known
without opening a module. `IO` is source-defined; open `Core.IO` to use it.

```sh
cargo run -p aremc -- --check examples/Core.arem
cargo run -p aremc -- --emit-rust examples/Core.arem
cargo run -p aremdoc -- --core Core.Cmp --output target/aremdoc-core-cmp
```

Comparison/numeric helpers are currently `Int`-specific. Broader native traits,
generic `Option`/`Result`, iterators, collections, and concurrency APIs are planned,
not implemented standard-library parity with Rust. See [Core's scope](Core/README.md).

### Type checking

```sh
cargo run -p aremc -- --check examples/Math.arem
```

Output:

```text
add : Int -> Int -> Int
square : Int -> Int
```

The checker supports let polymorphism, higher-order and recursive functions,
optional annotations, source imports, and source-located diagnostics. It checks
the entry file's own `main` against `IO<Unit>` when present, but does not execute
or emit code. It also checks opaque wrappers, source-defined Monad implementations,
and explicit foreign signatures. Blanket `open rust` imports remain unsupported. See
[the current checker limits](docs/language.md#initial-type-checker) for details.

Check [the multi-module example](examples/modules/Main.arem):

```sh
cargo run -p aremc -- --check examples/modules/Main.arem
```

`open Math.Arithmetic` loads `Math/Arithmetic.arem` from the entry directory and
makes values accessible as either `add` or `Math.Arithmetic.add`. A parent
`Math.arem` file is not required. The checker prints `answer : Int`.

Use `--source-root DIR` to choose a different import root. Missing modules,
cyclic imports, and errors inside dependencies produce source-located diagnostics.
See [module policies](docs/language.md#modules) for current export and lookup rules.

All module declarations are private by default. Use `pub let`, `pub type`,
`pub trait`, or `pub foreign` to expose an API. `pub type` exposes its constructor
unless declared `opaque`; public signatures cannot leak private types. `main`
does not need `pub`. Monad implementations target their action type directly:
`impl<'a> Monad for IO<'a>`, not a separate IOMonad marker.

Imports support selectors: `open Core.IO (IO, print_line)` imports a type and a
function; `open Library (Box (Box))` imports only the wrapper constructor.
`unopen` uses the same syntax to hide selected unqualified imports, for example
`unopen Core.Prelude (abs)`. Qualified access remains available.

### Rust library emission

Generate a library from Arem and call it from
[a Rust program](examples/rust_consumer.rs):

```sh
cargo run -p aremc -- --emit-rust examples/Math.arem -o target/arem_math.rs
rustc --edition=2024 --crate-type=lib --crate-name arem_math target/arem_math.rs -o target/libarem_math.rlib
rustc --edition=2024 examples/rust_consumer.rs --extern arem_math=target/libarem_math.rlib -o target/arem_consumer
./target/arem_consumer
```

The program prints `42`. Omit `-o` to write Rust to stdout. The compiler refuses
to overwrite an existing output file, including the input source; use a new
filename when repeating the example.

The first backend supports monomorphic function bindings, fully applied calls,
source imports, recursion, local values, conditionals, and primitive types. Arem
`Int` maps provisionally to checked `i64` arithmetic, and strings use owned Rust
`String` values with clones on reads. The Rust API exposes only the entry module's
own `pub let` functions under their source names; private helpers stay internal.

An initial tree-shaking pass preserves every public entry export and emits only
the functions they transitively call. Unused imported functions and entire dead
implementation modules are omitted, including unused `Core` helpers. All loaded
source is still type-checked, and strict initializers are never silently discarded.

Polymorphic/higher-order emission, partial applications, top-level values, traits,
and IO entry points are not implemented. This produces a **Rust library**, not an
Arem executable; the Rust consumer above has its own host-side `main`. See
[backend limits](docs/language.md#initial-native-rust-backend) for details.

Long-term goals also include broader tree shaking, switch/match/case-style
expressions, and a Rust macro bridge. These are tracked in
[the roadmap](docs/roadmap.md). Single-constructor wrapper matching is implemented;
broader matching and Rust macro syntax remain future work.

### Development

Enter the development environment with `nix develop`, then run:

```sh
cargo check --workspace
cargo test --workspace
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
```

The existing Cargo configuration uses nightly-only compiler flags, so a nightly
Rust toolchain is required (provided by the Nix development shell).
