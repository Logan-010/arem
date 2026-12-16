# Arem Standard Library

Arem aims to have a comprehensive standard library, akin to Go's. However, this
entire standard library is not automatically included. Tree shaking allows your
code to compile to only what's needed rather than the entire massive standard
library.

## Core

Core is a portable library with minimal definitions and automatically imported
in any Arem program.

This is akin to Rust's `core` crate. It's portable, and can run anywhere.

## Std

Std is the main chunk of Arem's standard library. It includes many utilities and
tools for you to use as a developer, however has looser portability requirements
than Core. This is not guaranteed to compile anywhere, and therefore is not
included by default. It includes features such as a comprehensive Crypto module,
an Async runtime backed by Rust's Tokio, and en/decoding utilities.

Most modules in Arem's standard library are Rust crates/standard library ported
to Arem via Arem's direct Rust FFI.

## Test

Test is Arem's testing module and includes utilities for writing unit and
integration tests.
