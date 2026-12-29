# Portable Core and hosted Std

Arem `Core` depends on Rust `core` only. `Alloc` may also use Rust `alloc`;
`Std` provides hosted facilities. These are bundled Arem modules. The compiler
itself remains a hosted program.

`Core.IO` provides `defer`, `pure`, `bind` and `unsafe_perform_io`. Its portable
Rust library stores concrete thunks inline. Hosted `Std.IO` provides
`print_line` accepts both `Str` and `String`:

```ocaml
open Core.IO
open Std.IO

let main : IO<Unit> =
  let* _ = print_line "hosted output" in
  pure ()
```

`Core.Prelude` opens `Core.IO` internally. Ordinary opens do not re-export names,
so the Prelude's forwarding values remain `not`, `min`, `max`, `abs`, and
`signum`; programs still open IO explicitly. Std is not implicitly imported.
`Core`, `Alloc`, `Std`, and `Test` are reserved. Core can only import Core
modules; Alloc can only import Core and Alloc modules. Use `open Alloc.List`
for boxed lists, `open Alloc.Bytes` for Rust byte buffers and UTF-8 conversion,
and `open Alloc.String` for owned String trait evidence.

## Emit a no_std library

```sh
cargo run -p aremc -- --emit-rust --no-std Library.arem -o library.rs
rustc --edition=2024 --crate-type=rlib library.rs
```

The generated crate has `#![no_std]`. Live owned `String` signatures or
conversions add `extern crate alloc` and use `alloc::string::String`. Bare
string literals are Rust `&'static str` and do not require `alloc`. Live record fields count,
including nested/private String fields. Recursive layout edges also use alloc.
Unreachable String helpers or record layouts do not themselves introduce alloc.
Loaded foreign evidence mentioning String does require alloc, even when unused.
Prelude does not load that evidence. Opening `Alloc.String` opts into it.
No evidence adapter is executed at runtime. Final applications using
allocation-backed code must provide an allocator; final no_std binaries also
need appropriate target and panic handling.

The library backend supports ordinary trait-constrained generic functions,
generic records/enums, matching, and regular recursive data types; see
[library data](library-data.md). Native [Fn/FnOnce callback parameters](library-callables.md)
and statically known one- and two-stage opaque closure results need no
allocation themselves.
Callable record fields use `alloc`; [explicitly borrowed fields](library-data.md#borrowed-record-fields)
do not allocate. The bundled `Core.IO` portable Rust API can be emitted with
`--emit-rust --no-std --bundled Core.IO`. User functions can also return
inline IO actions, including actions selected by `if` or `match`. See
[the IO contracts](ffi.md).

Ordinary static traits, associated outputs, and pure Rust bridges now have
[native library contracts](library-traits.md). Explicit foreign evidence is
validated even when unused; evidence mentioning String also requires alloc.

Unused declarations in dependencies can be omitted, allowing Prelude's portable
IO dependencies in scalar libraries. Strict top-level initializers and foreign
implementation evidence are never silently discarded. Public entry records are
also emission roots. Unsupported entry-module
declarations or reachable operations still fail.

Any loaded Std module or explicit Rust `std::` mapping is rejected in no_std mode,
even if unused. This is a source-level boundary, not a verifier for arbitrary
external Rust crates: foreign declarations remain explicit trust promises.
`--no-std` requires `--emit-rust`; it cannot be combined with checking or hosted
executable emission. Output files are never overwritten.

Generate bundled hosted API documentation with
`aremdoc --infer --std Std.IO -o docs-std-io`; `--core Core.IO` documents the
portable API instead.
