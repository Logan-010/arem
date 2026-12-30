# Arem Standard Library

Arem aims to have a comprehensive standard library, akin to Go's. However, this
entire standard library is not automatically included. Tree shaking allows your
code to compile to only what's needed rather than the entire massive standard
library.

Core, Alloc, Std, and Test are separate `aremgo` library projects. Run `aremgo check`,
`aremgo build`, or `aremgo test` from the library's directory. These commands
compile every module in that project's `src/`, even if its namespace root
doesn't open it. Imports within that tier use the local sources; imports of
other tiers use the installed compiler's bundled sources.

Building `aremc` discovers and embeds each project's `.arem` files under
`src/`. For example, `Std/src/IO.arem` becomes `Std.IO`, and
`Core/src/Cmp/Ord.arem` becomes `Core.Cmp.Ord`. `src/<Tier>.arem` is the namespace
root. Programs import these modules normally without installing separate
packages or needing this checkout at runtime.

## Core

Core is a portable library using Rust's core crate. Only
`Core.Prelude` is automatically opened, not every Core module. Its internal
`Core.IO` import does not re-export IO names.

This is akin to Rust's `core` crate. It's portable, and can run anywhere.

## Alloc

Alloc uses Rust `core` and `alloc`. Open `Alloc.List` for boxed lists,
`Alloc.Vec` for owned Rust byte buffers, UTF-8 conversion, and `Vec`/`List`
conversion, or `Alloc.String` for owned `String` conversion, comparison, clone
evidence, concatenation, and character decoding. Use `String.from "text"` to
copy a borrowed literal into an owned string, and `String.chars` to decode it
into a list of characters.

This is akin to Rust's `alloc` crate. It's portable, and can run almost anywhere.

## Std

Std is the main chunk of Arem's standard library. It includes many utilities and
tools for you to use as a developer, however has looser portability requirements
than Core, so programs open its modules explicitly. The
[Std module guide](Std/README.md) lists the hosted IO, text and binary formats,
time, and cryptographic operations currently available.

Most modules in Arem's standard library are Rust crates/standard library ported
to Arem via Arem's direct Rust FFI.

Add registry or Git crates to `Std/Aremgo.toml` under `[cargo.dependencies]`.
`aremgo` supplies only the crates referenced by a consumer's generated Rust.
Opening a Std module alone does not add its crates. The installed tools ship
a vendor snapshot so consumers can build
offline. See [updating the snapshot](Std/README.md#updating-stds-vendored-rust-crates).

Like Rust's `std` crate, the main entry point into the standard library.

## Test

`open Test` brings boolean and borrowed equality assertions into scope for
unit and integration tests. See the [Test guide](Test/README.md).
