# Arem Standard Library

Arem aims to have a comprehensive standard library, akin to Go's. However, this
entire standard library is not automatically included. Tree shaking allows your
code to compile to only what's needed rather than the entire massive standard
library.

## Core

Core is a portable library using Rust's core crate. Only
`Core.Prelude` is automatically opened, not every Core module. Its internal
`Core.IO` import does not re-export IO names.

This is akin to Rust's `core` crate. It's portable, and can run anywhere.

## Alloc

Alloc uses Rust `core` and `alloc`. Open `Alloc.List` for the boxed linked list
or `Alloc.String` for owned String comparison and clone evidence.

This is akin to Rust's `alloc` crate. It's portable, and can run almost anywhere.

## Std

Std is the main chunk of Arem's standard library. It includes many utilities and
tools for you to use as a developer, however has looser portability requirements
than Core. This is not guaranteed to compile anywhere, and therefore is not
included by default. Currently `Std.IO` provides hosted console output and Rust IO
errors. Crypto, an Async runtime, and encoding utilities remain planned work.

Most modules in Arem's standard library are Rust crates/standard library ported
to Arem via Arem's direct Rust FFI.

Like Rust's `std` crate, the main entry point into the standard library.

## Test

Test is Arem's testing module and includes utilities for writing unit and
integration tests.
