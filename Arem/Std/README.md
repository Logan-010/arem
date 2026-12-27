# Arem Std

Standard library for Arem designed to be full. Includes a number of utilities
mainly linking external Rust crates into Arem via direct Rust FFI.

Currently implemented:

| Import | Available bindings |
| --- | --- |
| `Std` | Empty hosted namespace root |
| `Std.IO` | `print_line`, `IoError` (Rust `std::io::Error`) |

Open `Core.IO` for portable IO types/combinators and `Std.IO` for hosted output.
Printing is deferred until its IO action runs. Std is bundled but never opened
implicitly; it is rejected by `--emit-rust --no-std`. See
[portability and backend limits](../../docs/no-std.md).

Std is an [Aremgo library project](../README.md). Its implemented modules live
in `src/`. `aremgo check`, `build`, and `test` use Cargo offline in this project.
Installed tools carry the vendor snapshot, so projects whose only Rust
dependencies come from Std can build offline without a Cargo cache.

## Updating Std's vendored Rust crates

After editing `[rust-dependencies]` in `Aremgo.toml`, refresh the snapshot from
`Arem/Std`:

```sh
aremgo vendor > .cargo/config.toml.new &&
  mv .cargo/config.toml.new .cargo/config.toml
aremgo check
```

Commit `vendor/`, `.cargo/config.toml`, and `Aremgo.lock` together with the
manifest change.
Rebuild `aremgo` and `aremlsp` to ship the new snapshot. The vendor command is
the step that may fetch newly added or updated Rust crates.

The modules below are future plans, not implemented APIs.

## TO-DO

Extend hosted Rust standard-library integrations beyond `Std.IO`.

## Modules

### Archive

The Std.Archive module is containers for archive formats. Uses Rust zip crate
for zip archives and tar for tar archives.

### Async

Async primitives and runtime using the Tokio runtime as a backend.

Green threads, async IO, tasks, synchronization, etc.

### Crypto

A comprehensive crypto suite for hashing, encryption, etc.

Crypto.Aead contains authenticated encryption primitives like
(X)ChaCha20Poly1305, AesGcm, AesGcmSiv, etc. Backed by RustCrypto crates.

Crypto.Hash contains hashing primitives such as Blake3 via the Blake3 crate,
and Sha256/512 via sha2.

Crypto.PwHash contains secure password hashing like Argon2 backed by the argon2
crate.

Crypto.Ecc contains asymetric cryptography primitives like ed25519 and x25519
again backed by RustCrypto crates.

Finally, for now, Crypto.Kem contains MlKem and post quantum crypto primitives
(AGAIN backed by RustCrypto).

### Compress

Compress module contains utilities for file compression, specifically the
Deflate family.

### Log

Logging utilities based off of the tracing and tracing-subscriber crate.

### Encoding

Encoding formats. Base64 backed by the `base64` crate, and json, cbor, toml, and
postcard serialization backed by Rust's serde derive traits and serde-jsom,
ciborium, toml, and postcard crates.

### Time

Module for handling time backed by `jiff`.

### Print

Printing utilities. Backed by Rust standard library.

### Regexp

Regex backed by the `regex` crate.

### Image

Image en/decoding backed by the image crate. Many formats supported, but worth
noting is that only those used are actually compiled into your program, so
importing Image alone does not bloat your application/library.
