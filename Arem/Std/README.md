# Arem Std

Std bridges Arem to Rust's hosted standard library and external crates. Open
each module explicitly; `open Std` does not import its children.

| Import | Available operations | Rust backing |
| --- | --- | --- |
| `Std.IO` | Standard streams, boxed `Reader`/`Writer` handles, byte IO, UTF-8 line input, line printing, and `IoError` construction | `std::io` |
| `Std.Print` | `line` and `line_or_panic`, writing and flushing stdout | `Std.IO` |
| `Std.Env` | `var`, reading an environment variable as Unicode text; `argv`, returning `Vec<String>` in command-line order, including the program name | `std::env` |
| `Std.Fs` | `file_exists`, `read_text`, `write_text`, `read_bytes`, `write_bytes`, `open_file`, `create_file`, `create_dir_all`, `remove_file` | `std::fs` |
| `Std.Time` | Monotonic `now`, `elapsed`, `duration_parts`; wall-clock `wall_now`, `from_unix_seconds`, `unix_seconds` | `std::time`, `jiff` |
| `Std.Random` | `buffer`, `boolean`, and `u64` using the thread-local generator | `rand` |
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
| `Std.Async` | Tokio runtime, `block_on`, `forkAsync`, `forkIO`, timer futures, `join`, cancellation, and one-shot channels | `tokio` |
| `Std.Async.Fs` | Futures to read or write file bytes and check whether a path exists | `tokio` |
| `Std.Async.IO` | Standard streams, boxed `Reader`/`Writer` handles, and futures for reading, writing, and flushing | `tokio::io` |
| `Std.Async.HTTP` | Timed HTTP(S) client and bounded GET futures | `reqwest`, `tokio` |
| `Std.Concurrent` | Single-slot `MVar`, `available_parallelism`, `forkOS`, and `join_thread` | `std::sync`, `std::thread` |
| `Std.Concurrent.IOVar` | Shared cell with `read`, `swap`, and `write` | `std::sync::Mutex` |
| `Std.Concurrent.SyncChannel` | Bounded multi-producer, single-consumer channels, including zero-capacity rendezvous | `std::sync::mpsc` |
| `Std.Concurrent.Sem`, `Std.Concurrent.QSem`, `Std.Concurrent.QNSem` | Counting, FIFO single-permit, and FIFO weighted semaphores | `std::sync` |
| `Std.Log.Tracing`, `Std.Log.TracingSubscriber` | Levelled message events and a process-wide stderr subscriber | `tracing`, `tracing-subscriber` |
| `Std.Crypto.Hash.Blake3` | Unkeyed `hash` and lowercase `to_hex` | `blake3` |
| `Std.Crypto.Hash.Sha2` | `sha224`, `sha256`, `sha384`, `sha512`, `sha512_224`, `sha512_256`, returning raw digest bytes | `sha2` |
| `Std.Crypto.Ecc.Ed25519` | PEM key import, public key derivation, `sign`, strict `verify`, and raw signature import/export | `ed25519-dalek` |
| `Std.Crypto.Ecc.X25519` | Key generation, wire public keys, and shared-secret agreement | `x25519-dalek` |
| `Std.Crypto.Kem.MlKem` | ML-KEM-768 key generation, wire public keys, encapsulation, and decapsulation | `ml-kem` |
| `Std.Crypto.PwHash.Argon2` | Argon2id PHC password hashing and verification, plus caller-salted 32-byte raw hashing | `argon2` |
| `Std.Crypto.Aead.AES.GCM`, `Std.Crypto.Aead.AES.GCMSIV`, `Std.Crypto.Aead.ChaCha` | Key generation/import and authenticated encryption with AES-256-GCM, AES-256-GCM-SIV, or ChaCha20-Poly1305 | RustCrypto AEAD crates |
| `Std.Crypto.Aead.XChaCha` | XChaCha20-Poly1305 key generation/import, packed and detached encryption and decryption | `chacha20poly1305` |

In-memory operations return their values directly. Bind them with `let`,
including fallible operations that return a native or documented Arem error
inside `Result`. Use `let*` to sequence `IO` actions such as file access, clock
reads, shared-state operations, and calls that draw randomness. Binary inputs use
`Alloc.Vec.Vec<U8>`; use `Alloc.Vec` to convert between buffers and UTF-8
text. Std is rejected by `--emit-rust --no-std`; see
[portability and backend limits](../../docs/no-std.md).

Rebuild the tools after changing any bundled source or dependency.

`Std.Fs.file_exists path` checks a path in deferred `IO`;
`Std.Async.Fs.file_exists path` checks it when the future is polled. Both
follow symlinks and return `Ok true` for an existing path (including
directories), `Ok false` for a missing path, or `Err` if the check fails.

## Random values

`Std.Random.buffer : U32 -> IO<Vec<U8>>` allocates and fills exactly the
requested number of bytes when performed, including an empty buffer for
length zero. `boolean ()` and `u64 ()` produce uniform values in `IO`.

`Std.IO.other : String -> IoError` creates an error of kind `Other` from an
owned message. Use it directly, for example `Err (Std.IO.other (String.from "invalid input"))`.

## Standard streams

`stdin ()`, `stdout ()`, and `stderr ()` obtain handles through `IO` in both
modules. Stdin implements `Read`; stdout and stderr implement `Write`.
These bounds map to the corresponding native Rust traits, so the same
functions can use other Rust handles with matching trait evidence.

`read handle n` returns at most `n` bytes in one chunk (capped at 8192 bytes).
For a nonzero request, `Ok` with an empty buffer signals EOF. `write handle
bytes` writes the entire buffer or returns an error; `flush handle` drains
buffered output. Each operation returns the result paired with the handle,
even on error, so successive calls can reuse it.

```ocaml
open Alloc.Vec (from_utf8_text)
open Alloc.String (from)
open Core.IO (pure)
open Std.IO (stdout, write, flush)
open Test (assert_ok)

let main =
  let* output = stdout () in
  let* (written, output) = write output (from_utf8_text (String.from "hello\n")) in
  let () = assert_ok written in
  let* (flushed, _) = flush output in
  pure (assert_ok flushed)
```

The `Std.Async.IO` operations return unstarted futures instead. Use `await`
inside an async body or drive them with `Std.Async.block_on`. Async handles
need `Unpin` so the future can return them. Tokio performs stdin reads on a
blocking worker; once such a read starts it cannot be cancelled, and runtime
shutdown can wait for it. Piped input is the usual use for Tokio stdin.

### Boxed IO handles

Use `reader handle` or `writer handle` to turn an owned handle into a
`Reader` or `Writer`. These constructors return deferred `IO` actions and
consume the original handle. The resulting types let a function accept a
file, standard stream, or socket through one interface:

```ocaml
open Core.IO (IO)
open Std.Fs (open_file)
open Std.IO (Reader, reader, stdin)
open Test (assert_ok)

let input use_file path : IO<Reader> =
  if use_file then (let* file = open_file path in reader (assert_ok file))
  else (let* stream = stdin () in reader stream)
```

`Reader` works with `read`; `Writer` works with `write` and `flush`. Each
operation still returns the boxed handle alongside the result.

`Std.IO` uses `Box<dyn Read>` and `Box<dyn Write>`. `Std.Async.IO` uses
pinned boxes of Tokio's async traits with `Send`, so the underlying handle
doesn't have to implement `Unpin`. Both modules require handles that own
their data or borrow only `'static` data.

## Regex example

```ocaml
open Core.IO (IO, pure)
open Alloc.String (from)
open Core.Result (Result (Ok, Err))
open Std.Regexp (compile, is_match)
open Std.Print (line_or_panic)

let main : IO<Unit> =
  let pattern = compile (String.from "^[a-z]+$") in
  match pattern with
  | Err _ -> line_or_panic "Invalid pattern"
  | Ok regex ->
      let matched = is_match regex (String.from "arem") in
      if matched then line_or_panic "Matched" else pure ()
```

## Typed serialization

Import `Std` or a child module and use the bundled Serde derives with
`aremgo`. Your project does not need to add `serde` or a codec to its
`[cargo.dependencies]`. Annotate the decoder's result if the requested type
is not otherwise known.

```ocaml
open Core.Result (Result, Result (Ok, Err))
open Std.Encoding.Postcard (PostcardError, encode, decode)

#[derive ("serde::Serialize", "serde::Deserialize")]
type Packet = { id : U32; label : String }

let round_trip (packet : Packet) : Result<Packet, PostcardError> =
  let encoded = encode packet in
  match encoded with
  | Ok bytes -> decode bytes
  | Err error -> Err error
```

Serde helpers use `#[rust ("serde", "...")]`. For example, put
`#[rust ("serde", "rename = \"packetId\"")]` on a record field to rename it
in a format with field names. Rust validates the derives and trait bounds
when running `aremgo check`, `build`, or `test`. Typed decoders produce owned
values; decoding a value that borrows its input is outside this API. Custom
Rust implementations of the Serde traits used with in-memory codecs must
preserve purity. CBOR's file operations return `IO`.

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

`get`, `sleep`, `receive_async`, and the async file operations return futures
directly. Use `let`, rather than `let*`, to bind one before polling it.
Start a Tokio `runtime` with a positive worker
count when you're ready to execute them. Use `block_on rt future` to drive a
future directly, or `forkAsync rt future` to spawn it and `join rt task` to wait
for it. For HTTP and file operations, the completed future's value is itself a
`Result`. `abort` requests task cancellation and returns the handle; joining it
observes the outcome. Call `block_on`, `join`, and synchronous `receive` from
outside a Tokio runtime.
The HTTP client timeout is in milliseconds and includes reading the body.
`get` requires a successful status and enforces its byte limit while reading.
`channel` transfers one owned value. `receive_async` creates a future that waits
on its receiver without blocking an async worker. `Future<T, Op>` stores the
concrete operation `Op` inline. The library does not allocate a box for each
future. Tokio and the underlying I/O can still allocate; the hosted executable
backend also retains its general boxed callable and `IO` representation.
The compiler infers `Op` for Arem async bodies, including the standard-library
operations. Futures from different bodies can have distinct operation types
even when their results match.

Arem code can define its own futures with `let async` and `async (...)`.
For example, this function waits for a timer before returning its message:

```ocaml
open Std.Async (sleep)

let async delayed_message (message : String) : String =
  let () = await (sleep 25u64) in
  message

let pending = async (await (delayed_message "Hello async"))
```

Calling `delayed_message` creates a future. Its body runs only when the future
is polled. `await (...)` suspends inside an async body until its operand is ready.
It accepts a future directly or a deferred `IO` action that constructs one.
Pass the resulting `pending` future to `block_on` or `forkAsync`.
To write a manual `poll` implementation, see the
[Rust FFI example](../../examples/concurrency/interop).

A Rust foreign function returning a named `Send` Rust future `F` with output
`T` can return `(F, PhantomData<fn() -> T>)` to implement an Arem declaration
returning `IO<Future<T, F>>`. For Rust callers, generated `__arem_future`
exports `future` to wrap a native future and `into_future` to turn a bundled
operation into a native future. `forkAsync` also requires a `'static`
operation and a `Send + 'static` result.

`Std.Log.TracingSubscriber.init ()` installs a process-wide stderr subscriber
that records INFO, WARN, and ERROR events. A second global installation returns
`Err`. `Std.Log.Tracing` also offers DEBUG and TRACE events for applications
using a more verbose Rust subscriber.

## Concurrency

`available_parallelism ()` returns `IO<Result<U32, IoError>>`. Its
successful result is a positive estimate from the host and can be passed
directly to `Std.Async.runtime`. Both modules expose `available_parallelism`.

`Std.Async.forkIO` uses the `Runtime` from `Std.Async.runtime`; wait for its `Task<T>`
with `Std.Async.join`. It uses Tokio's blocking task pool so that a blocking
Arem action does not occupy an async worker. `forkOS` creates a dedicated OS
thread and reports spawn failure as `Err`; wait for it with `join_thread`.
With Rust panic unwinding enabled, both joins report a worker panic as an
`IoError`. Dropping a join handle detaches the work. Tokio cannot abort a
blocking task after it has started, and runtime shutdown waits for started
blocking tasks. Make sure every blocking task can finish before shutdown.

Both functions take a `Worker<T>`: a `fun once` with one `Unit` parameter
and an `IO<T>` body. The body is constructed and run on the worker only when
the fork action runs. Rust requires owned or `'static` captures that implement
`Send`, and a `Send + 'static` result. Pass `fun once` directly to the fork
when moving a locally bound handle into a worker, as in the thread example.

`new_empty ()` creates an empty `MVar`; `new value` creates a full one.
`share` returns another handle to the same slot without copying its value.
`take` empties the slot and waits if it was empty; `put` fills the slot and
waits if it was full. `try_take` returns `Err ()` for an empty slot and
`try_put` returns the uninserted value in `Err` for a full slot. There is no
timeout, wake-up order guarantee, or automatic end-of-stream notification.

`Std.Concurrent.IOVar` starts full and never waits for a value to arrive.
`read` clones a snapshot, `swap` atomically replaces a value and returns the old
one, and `write` replaces it without returning it. `share` duplicates the
handle, not the stored value.

`Std.Concurrent.SyncChannel.channel capacity` returns a sender and a single
receiver. Sends wait for buffer space; at capacity zero, they wait for a
receiver to take the value. Use `share_sender` for multiple producers.
Receiving after the last sender has dropped and the buffer has drained
returns an error. Sending after the receiver has dropped returns the unsent value.

`Sem.wait` consumes one permit, `try_wait` reports immediately if none is
available, and `signal` adds one. `QSem` serves waiting callers in FIFO
order. `QNSem.wait` takes a quantity and grants all requested permits at
once, in FIFO order; a smaller request cannot pass a larger one already
waiting. A zero-quantity wait returns immediately. Semaphore signals return
an error without changing the count if it would exceed `U32` capacity.
These primitives can block; use `forkIO` or `forkOS` for blocking workers.

The [runnable concurrency examples](../../examples/concurrency) show futures,
Tokio tasks, dedicated threads, and shared synchronization in one Aremgo project.

```ocaml
open Core.IO (IO, pure)
open Std.Async (available_parallelism, runtime, forkIO, join)
open Std.Concurrent (new_empty, share, put, take)
open Std.Print (line_or_panic)
open Test (assert_ok)

let main : IO<Unit> =
  let* workers = available_parallelism () in
  let* started = runtime (assert_ok workers) in
  let rt = assert_ok started in
  let rt_ref = &rt in
  let* cell = new_empty () in
  let cell_ref = &cell in
  let* writer = share cell_ref in
  let* task = forkIO rt_ref (fun once _ -> put (&writer) "Hello from a task") in
  let* message = take cell_ref in
  let* finished = join rt_ref task in
  let () = assert_ok finished in
  line_or_panic message
```

## Cryptography

SHA-2 functions consume `Vec<U8>` and return the raw digest bytes. Use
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

After editing `[cargo.dependencies]` in `Aremgo.toml`, refresh the snapshot from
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
