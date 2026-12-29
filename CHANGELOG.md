# Changelog

All notable changes to Arem are documented here. Arem follows
[semantic versioning](https://semver.org) and keeps a changelog for every
release. The `v0.1` line is the first public compiler release.

## [Unreleased]

- Added `Alloc.String.concat`, concatenating two strings in order, and
  `Std.Env.argv`, returning the program's command-line arguments in order
  as `Vec<String>` when the action runs.
- String literals are borrowed Rust text (`Str`). Use `String.from` from
  `Alloc.String` to copy a literal into an owned `String`.
- Foreign macro declarations now put `pure`, `safe`, or `unsafe` after
  `foreign`, replacing the trailing `trust` clause.
- Module-level `test name = expression` declarations compile to Rust unit
  tests and can be run with `aremgo test`.
- `aremgo test` also discovers `tests/*.arem` as separate Cargo integration
  test targets using the same `test` declarations.
- `aremfmt` formats Arem source without changing comments or literals and
  supports `--check` and `--write`.
- `aremlsp` serves compiler diagnostics, inferred-type hover, and
  go-to-definition over stdio, including for unsaved Aremgo project files.
- `tree-sitter-arem` provides a native Tree-sitter parser and syntax
  highlighting queries for `.arem` files.

## [0.1.0] - 2026-12-26

First release of the Arem compiler (`aremc`). Arem is a purely functional,
OCaml-flavored language that transpiles to Rust and interoperates directly with
Rust. The bounded scope of this release is defined by the
[v0.1 acceptance matrix](docs/v0.1-acceptance.md).

### Language

- Expressions, `let`/`let rec` bindings, `fun`/`fun once` (reusable `Fn` versus
  consuming `FnOnce`), currying, partial application, and let-polymorphic
  inference.
- Algebraic data types, generic immutable records, and product (`A * B * C`)
  types, with exhaustive matching, nested and literal patterns, `when` guards,
  and alternative (`p | q`) / alias (`x as p`) patterns in match arms, function
  parameters, and `let*` bindings.
- Direct regular recursive data types with boxed layout edges (`Core.List`,
  `Alloc.List`).
- Native Rust-style traits and implementations: explicit bounds, associated
  types and qualified projections, `Self`, in-scope implementations, and
  ordinary source-defined `Monad` dispatch.
- Trait-driven operator inference (arithmetic and comparison) that preserves
  native Rust associated outputs.
- The IO monad defined in ordinary Arem source, with no private compiler
  primitives: deferred, consuming actions run only through `main`, and fallible
  foreign calls return `IO<Result<T, E>>`.
- `foreign` declarations — functions, types, and `foreign macro` — with declared
  trust levels bridging Rust.
- Modules, imports with selectors, `pub`/`open`/`unopen`, and `public open`
  re-exports.

### Compiler (`aremc`)

- `--check` with inferred signatures and source-located diagnostics.
- `--emit-rust-bin`: a typed executable backend with recursive specialization,
  typed closure factories, strict source-order initialization, and an IO entry
  point.
- `--emit-rust`: a Rust-library backend with `--no-std` portable output, generic
  functions, native `Fn`/`FnOnce` callback parameters, records/enums, native
  trait contracts, borrowed fields with explicit lifetimes, and instance state.
- First-order tree shaking, dead implementation-module omission, and stable
  output; failed lowering leaves no partial output.
- Fixed-width numeric types (`U64`…`U8`, `I64`…`I8`, `F64`, `F32`) with
  Rust-style suffixes and Rust-profile overflow behavior.

### Standard library (`Core` / `Alloc` / `Std`)

- Portable, allocation-free `Core`: `Core.Bool`, `Core.Cmp`, `Core.Num`
  (including `Zero`/`One`/`Signed` and `Core.Num.Convert`), `Core.Option`,
  `Core.Result`, `Core.IO`, `Core.Function`, and `Core.Prelude`.
- `Alloc.List` and `Alloc.String` for allocation-backed portable data (`core` +
  `alloc` only).
- Hosted `Std.IO` for console output and process support.

### Tooling

- `aremdoc`: HTML API documentation for the supported subset, including
  `--infer` checked signatures and bundled Core modules.
- `aremgo`, `aremfmt`, and `aremlsp` ship as placeholders in v0.1.

### Not yet in v0.1

- Tree shaking for generic specializations, types/traits, and executable
  initialization.
- Foreign declarations with borrowing, methods, and generic layouts; automatic
  dependency tooling.
- Runtime-selected polymorphic callables, callable results with more than two
  stages, and IO nested inside data containers.
- Mutual/type-changing recursion, stack-safe execution, and value-let
  destructuring patterns such as `let x as (a, b) = e`.
- Trait-based `Clone`/`Copy`/`Eq`/`Ord`, generic iterators, strings/collections,
  and formatting in `Core`.
- `IOVar`/`MVar` and general concurrency.

These are tracked in the [roadmap](docs/roadmap.md) and [TODO.md](TODO.md).
