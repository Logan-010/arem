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
| `Std.Archive.Tar`, `Std.Archive.Zip` | Create an archive with one regular file, or read one named entry with a byte limit | `tar`, `zip` |
| `Std.Async` | Tokio runtime, timer tasks, `join`, cancellation, and one-shot channels | `tokio` |
| `Std.Async.Fs` | Start a task to read or write file bytes | `tokio` |
| `Std.Async.HTTP` | Timed HTTP(S) client, bounded GET response tasks | `reqwest`, `tokio` |
| `Std.Log.Tracing`, `Std.Log.TracingSubscriber` | Levelled message events and a process-wide stderr subscriber | `tracing`, `tracing-subscriber` |
| `Std.Crypto.Hash.Blake3` | Unkeyed `hash` and lowercase `to_hex` | `blake3` |
| `Std.Crypto.Hash.Sha2` | `sha224`, `sha256`, `sha384`, `sha512`, `sha512_224`, `sha512_256`, returning raw digest bytes | `sha2` |
| `Std.Crypto.Ecc.Ed25519` | PEM key import, public key derivation, `sign`, strict `verify`, and raw signature import/export | `ed25519-dalek` |
| `Std.Crypto.Ecc.X25519` | Key generation, wire public keys, and shared-secret agreement | `x25519-dalek` |
| `Std.Crypto.Kem.MlKem` | ML-KEM-768 key generation, wire public keys, encapsulation, and decapsulation | `ml-kem` |
| `Std.Crypto.PwHash.Argon2` | Argon2id PHC password hashing and verification, plus caller-salted 32-byte raw hashing | `argon2` |
| `Std.Crypto.Aead.AES.GCM`, `Std.Crypto.Aead.AES.GCMSIV`, `Std.Crypto.Aead.ChaCha` | Key generation/import and authenticated encryption with AES-256-GCM, AES-256-GCM-SIV, or ChaCha20-Poly1305 | RustCrypto AEAD crates |
| `Std.Crypto.Aead.XChaCha` | XChaCha20-Poly1305 key generation/import, packed and detached encryption and decryption | `chacha20poly1305` |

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

## Archives, tasks, and logging

Archive operations take in-memory bytes. Entry names are exact, relative
forward-slash paths such as `docs/readme.txt`. Both readers return only regular
file contents and reject entries exceeding the caller's byte limit. They never
write files. Use `Std.Fs.write_bytes` if you want to save the result under a
path chosen by the application. TAR support is for uncompressed TAR; ZIP
supports stored and deflated entries.

Start a Tokio `runtime` with a positive worker count and keep it alive until
its tasks finish. Running a `get`, `sleep`, or async file action starts a task;
`join` waits for it and returns task failures as `IoError`. For HTTP and file
tasks, the joined value is itself a `Result` for the operation. `abort` requests
cancellation and returns the handle; joining it observes the outcome. `channel` transfers one owned
value. `join` and `receive` are blocking boundaries for hosted Arem code.
The HTTP client timeout is in milliseconds and includes reading the body.
`get` requires a successful status and enforces its byte limit while reading.
There is no general Arem-to-Tokio `Future` or task callback ABI yet.

`Std.Log.TracingSubscriber.init ()` installs a process-wide stderr subscriber
that records INFO, WARN, and ERROR events. A second global installation returns
`Err`. `Std.Log.Tracing` also offers DEBUG and TRACE events for applications
using a more verbose Rust subscriber.

## Cryptography

SHA-2 actions consume `Vec<U8>` and return the raw digest bytes. Use
`Std.Encoding.Base64.encode` when a text representation is needed.

Ed25519 imports unencrypted PKCS#8 private keys with `signing_key_from_pem`
and SubjectPublicKeyInfo public keys with `verifying_key_from_pem`.
`verifying_key` borrows a signing key to derive its public counterpart.
`sign` consumes the signing key and message, and `signature_to_bytes` borrows
the signature to export its raw 64 bytes. The signing key is zeroized on
drop; the PEM input is an ordinary `String`.

The AEAD modules generate 256-bit keys from the host RNG or import exactly
32 key bytes. Call `encrypt` with the key, plaintext, and associated data,
in that order. The returned packet is the random nonce followed by the
ciphertext and 16-byte tag. The nonce is 24 bytes for XChaCha20-Poly1305
and 12 bytes for the other algorithms. Call `decrypt` with the same key and
associated data; it returns `Err` on failed authentication.

`Std.Crypto.Aead.XChaCha.generate_nonce ()` supplies a random nonce for the
detached API. `encrypt_detached key nonce plaintext aad` returns
`(ciphertext, tag)`. `decrypt_detached key nonce ciphertext tag aad`
authenticates before returning plaintext. Both accept exactly 24-byte
nonces, and decryption requires a 16-byte tag. Never reuse a nonce with
the same key. For the algorithms with 12-byte random nonces, rotate keys
before 2³² encryptions.

X25519 uses 32-byte wire public keys and rejects noncontributory peer keys.
Authenticate peer keys and pass the agreed secret through the protocol's key
derivation function before using it for encryption. ML-KEM uses the 768
parameter set. Its `encapsulate` returns `(ciphertext, secret)`; decapsulation
rejects a wrong wire length and uses ML-KEM's implicit rejection for
correctly sized invalid ciphertexts. Exported shared-secret bytes are ordinary
buffers.

Argon2id `hash` returns a salted PHC string. `verify` returns `Ok false` for a
mismatch and `Err` for malformed or unsupported hashes. It accepts version 19
and caps verification at 64 MiB, six iterations, and four lanes.
`hash_raw password salt` takes raw bytes for both arguments and returns exactly
32 bytes, using Argon2id version 19, 19,456 KiB of memory, two iterations, and
one lane. The salt must be at least eight bytes; use a fresh random 16-byte
salt and store it separately when the result must be reproducible.

## Building the library

Std is an [Aremgo library project](../README.md). Its implemented modules live
in `src/`. `aremgo check`, `build`, and `test` use Cargo offline in this project.
Installed tools carry the vendor snapshot, so projects whose only Rust
dependencies come from Std can build offline without a Cargo cache.
Each target links only the crates referenced by its generated Rust. Local
checks, builds, and tests use a pruned lock under `target/`; `aremgo vendor`
updates the committed lock for the full Std snapshot.

The Rust sources in `ffi/` adapt APIs that need Rust-only types, native futures,
or mutable local buffers. The compiler embeds them only for matching bundled
foreign calls. Arem applications import the modules above normally.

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
