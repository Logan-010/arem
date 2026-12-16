# Arem

<!--toc:start-->
- [Arem](#arem)
  - [A Rust Extension of Monads - What?](#a-rust-extension-of-monads-what)
  - [A Rust Extension of Monads - Why?](#a-rust-extension-of-monads-why)
  - [A Rust Extension of Monads - How?](#a-rust-extension-of-monads-how)
  - [TO-DO](#to-do)
    - [Documentation](#documentation)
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
`aremlsp` are currently placeholders. The IO runtime is not implemented yet. See
[the language design](docs/language.md) for approved requirements and open questions.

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
or emit code. Traits, Rust imports, and foreign calls are explicitly rejected. See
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
`String` values with clones on reads. The Rust API exposes the entry module's own
functions under their source names.

Polymorphic/higher-order emission, partial applications, top-level values, traits,
and IO entry points are not implemented. This produces a **Rust library**, not an
Arem executable; the Rust consumer above has its own host-side `main`. See
[backend limits](docs/language.md#initial-native-rust-backend) for details.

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
