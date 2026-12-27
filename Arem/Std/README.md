# Arem Std

Std bridges Arem to Rust's hosted standard library and external crates. Open
each module explicitly; `open Std` does not import its children.

| Import | Available operations | Rust backing |
| --- | --- | --- |
| `Std.IO` | `print_line`, `print_line_or_panic`, and `IoError` | `std` |
| `Std.Print` | `line` and `line_or_panic`, writing and flushing stdout | `Std.IO` |
| `Std.Env` | `var`, reading an environment variable as Unicode text | `std::env` |
| `Std.Fs` | `read_text`, `write_text`, `read_bytes`, `write_bytes`, `open_file`, `create_file`, `create_dir_all`, `remove_file` | `std::fs` |
| `Std.Time` | Monotonic `now`, `elapsed`, `duration_parts`; wall-clock `wall_now`, `from_unix_seconds`, `unix_seconds` | `std::time`, `jiff` |
| `Std.Regexp` | `compile`, `is_match`; clone a compiled regex explicitly to reuse it | `regex` |
| `Std.Encoding.Base64` | `encode` and `decode`, using the standard padded alphabet | `base64` |
| `Std.Encoding.Json` | Typed `encode`, `encode_pretty`, `decode`; dynamic `parse`, `stringify`, `stringify_pretty` | `serde_json` |
| `Std.Encoding.Toml` | Typed `encode`, `decode`; dynamic `parse`, `stringify` | `toml` |
| `Std.Encoding.Cbor` | Typed `encode`, `decode_as`, `read_as`, `write_as`; dynamic `decode`, `read`, `write` | `ciborium` |
| `Std.Encoding.Postcard` | Typed `encode` to an owned byte buffer and `decode` from it | `postcard` |
| `Std.Encoding.Serde` | `Serialize` and `DeserializeOwned` bounds for generic functions | `serde` |
| `Std.Compress` | `compress_zlib`, `decompress_zlib` with a caller-supplied maximum output size | `miniz_oxide` |
| `Std.Image` | `decode`, `dimensions`, `save` for PNG and JPEG | `image` |
| `Std.Crypto.Hash.Blake3` | Unkeyed `hash` and lowercase `to_hex` | `blake3` |
| `Std.Crypto.Ecc.Ed25519` | `verifying_key_from_pem`, `signature_from_bytes`, strict `verify` | `ed25519-dalek` |

Open `Core.IO` to sequence the deferred actions. Fallible calls return `Result`
with native errors or a documented Arem error type. Binary inputs use
`Alloc.Bytes.Vec<U8>`; use `Alloc.Bytes` to convert between buffers and UTF-8
text. Operations generally take ownership of their inputs so they can run
after the action is built. Std is rejected by `--emit-rust --no-std`; see
[portability and backend limits](../../docs/no-std.md).

Rebuild the tools after changing any bundled source or dependency.

```ocaml
open Core.IO (IO, pure)
open Core.Result (Result (Ok, Err))
open Std.Regexp (compile, is_match)
open Std.Print (line_or_panic)

let main : IO<Unit> =
  let* pattern = compile "^[a-z]+$" in
  match pattern with
  | Err _ -> line_or_panic "Invalid pattern"
  | Ok regex ->
      let* matched = is_match regex "arem" in
      if matched then line_or_panic "Matched" else pure ()
```

## Typed serialization

Import `Std` or a child module and use the bundled Serde derives with
`aremgo`. Your project does not need to add `serde` or a codec to its
`[rust-dependencies]`. Annotate the decoder's result if the requested type
is not otherwise known.

```ocaml
open Core.IO (IO, pure)
open Core.Result (Result, Result (Ok, Err))
open Std.Encoding.Postcard (PostcardError, encode, decode)

#[derive ("serde::Serialize", "serde::Deserialize")]
type Packet = { id : U32; label : String }

let round_trip (packet : Packet) : IO<Result<Packet, PostcardError>> =
  let* encoded = encode packet in
  match encoded with
  | Ok bytes -> decode bytes
  | Err error -> pure (Err error)
```

Serde helpers use `#[rust ("serde", "...")]`. For example, put
`#[rust ("serde", "rename = \"packetId\"")]` on a record field to rename it
in a format with field names. Rust validates the derives and trait bounds
when running `aremgo check`, `build`, or `test`. Typed decoders produce owned
values; decoding a value that borrows its input is outside this API.

Postcard puts no schema in the message. The sender and receiver must agree on
the field order, variant order, and types. Its decoder reads one value and can
ignore trailing bytes. CBOR's `decode_as` likewise reads the first item.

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

## Planned bridges

- Archive: ZIP via `zip` and TAR via `tar`; their reader and extraction APIs
  use mutable receivers.
- Async: a Tokio runtime, async IO and HTTP, tasks, and synchronization.
  This needs a usable boundary for native Rust futures.
- Logging: `tracing` and `tracing-subscriber`. Arem's module-local macro calls
  pass values and cannot supply tracing's structured field tokens.
- Crypto: SHA-2, Argon2, X25519, ML-KEM, signing, and RustCrypto AEADs
  (ChaCha20Poly1305, AES-GCM, AES-GCM-SIV). These need additional interop for
  Rust traits, fixed-size byte arrays, mutable state, or typed key material.
