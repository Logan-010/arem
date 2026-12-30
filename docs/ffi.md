# Deferred IO and Rust interoperability

`IO<T>` marks a deferred, consuming action that returns `T`. Constructing or
sequencing an action does not run it. A hosted executable runs `main : IO<Unit>`
after its strict initializers. `unsafe_perform_io` explicitly crosses the purity
boundary; its caller is responsible for the safety of that use.

## Monad bind sugar

`Core.IO` defines `defer`, `pure`, `bind`, and `unsafe_perform_io` in ordinary
Arem source. `let* value = action in body` dispatches through the source-defined
`Core.Monad.Monad` instance of the action type. It neither performs the action
early nor unwraps an inner `Result`: for `IO<Result<T, E>>`, the bound value
is still `Result<T, E>`. Binding a `Result<T, E>` directly skips the
continuation on `Err`, and binding `Option<T>` skips it on `None`.

### Nested monad sequencing

Use `let**` to bind the success value of an `IO<Result<T, E>>`. The result
stays in `IO<Result<_, E>>`: if the action returns `Err`, the continuation
is skipped and the original error is returned.

```ocaml
open Core.IO (IO, pure)
open Core.Option (Option, Option (Some, None))
open Core.Result (Result, Result (Ok))
open Std.Fs (open_file, create_file)
open Std.IO (IoError, Reader, Writer, reader, writer, stdin, stdout)

let input (path : Option<String>) : IO<Result<Reader, IoError>> =
  match path with
  | Some p -> let** file = open_file p in
              let* handle = reader file in pure (Ok handle)
  | None -> let* stream = stdin () in
            let* handle = reader stream in pure (Ok handle)

let output (path : Option<String>) : IO<Result<Writer, IoError>> =
  match path with
  | Some p -> let** file = create_file p in
              let* handle = writer file in pure (Ok handle)
  | None -> let* stream = stdout () in
            let* handle = writer stream in pure (Ok handle)

let handles input_path output_path : IO<Result<Reader * Writer, IoError>> =
  let** source = input input_path in
  let** destination = output output_path in
  pure (Ok (source, destination))
```

Each extra star descends one more layer. For example, `let***` over
`IO<Result<Option<T>, E>>` binds `T`, skips the continuation on `Err` or
`Ok None`, and expects a continuation returning `IO<Result<Option<U>, E>>`.
All leading `IO` layers are sequenced in a single deferred action. Short-circuit
layers keep their order and error types; an `IO` after a `Result` or `Option`
cannot be traversed by the same bind. The input must identify the layers being
bound.

### Exact reads and complete writes

`Std.IO.read_exact input 32` returns exactly 32 bytes or an `UnexpectedEof`
error if the stream ends early. `Std.IO.write_all output bytes` writes the
entire buffer without flushing and is equivalent to `Std.IO.write`.
Both operations return the handle on success or failure. Use `let*` to
unpack the result and handle as a pair, then match the `Result`:

```ocaml
let* (chunk, input) = read_exact input 32 in
match chunk with
| Ok salt -> pure (Ok (salt, input))
| Err err -> pure (Err err)
```

`Std.IO.read_line input` returns `IO<Result<Option<String>, IoError> * Reader>`
for a boxed reader. It includes the newline
when present, accepts a final line without a newline, and returns `Ok None`
only when no bytes remain. Invalid UTF-8 returns an `IoError`.

## Foreign calls and errors

```ocaml
open Core.IO
open Core.Result
open Std.IO

foreign write_file : Str -> Str -> IO<Result<Unit, IoError>> =
  rust "std::fs::write"

let main : IO<Unit> =
  let* result = write_file "." "not directory contents" in
  match result with
  | Ok _ -> pure ()
  | Err _ -> print_line_or_panic "Could not write the file"
```

Ordinary `foreign` declarations must return `IO<T>`. Rust paths are explicit
identifiers, not expressions or macros. Use `Unit` for a nullary Rust function,
and consuming curry stages where later arguments capture earlier owned ones.
Rust validates the Rust signature against the declared Arem types.

For a deterministic foreign operation that does not touch external or shared
state, prefer `foreign pure` when its signature is supported. Otherwise, a pure
Arem wrapper can run a private foreign action with `unsafe_perform_io`. Alloc
uses this for native vector operations and limits internal mutation to buffers
it owns.

Use a module-local `foreign async` declaration for a Rust `async fn` or
a Rust function returning a future. Write the result of awaiting it as the
final type. The call must be fully applied inside `await (...)`, which
polls the native future without boxing it. Use an Arem async function
to expose the operation as a first-class Arem future:

```ocaml
open Alloc.Vec (Vec)
open Core.Result (Result)
open Std.IO (IoError)

foreign async read_inner : String -> Result<Vec<U8>, IoError> =
  rust "tokio::fs::read"

pub let async read_bytes (path : String) : Result<Vec<U8>, IoError> =
  await (read_inner path)
```

Use [`foreign macro`](language.md#rust-macro-invocation) for Rust
expression macros, including those from external crates. Use
[`#[derive(...)]` or `#[rust(...)]`](language.md#rust-derives-and-attributes)
to apply derives or attribute macros to generated Rust types.

`Core.Result.Result<T, E>` is the native Rust `core::result::Result<T, E>` in
both backends. The error is an ordinary owned value. It need not implement
`Display`, `Any`, or `'static` for exception transport: there is no exception
channel. Handle or propagate errors explicitly using `match` or Result helpers.
Remove old `throws E` clauses, replace `IO<T>` with `IO<Result<T, E>>`, and
replace `catch` with a match on the result. Rust panics retain Rust behavior.

`Std.IO.print_line` returns `IO<Result<Unit, IoError>>`. For programs that
deliberately want Rust's panic-on-console-failure behavior,
`Std.IO.print_line_or_panic` is the explicit convenience function. `Core.IO`
does not depend on strings or hosted facilities.
For handle-based input and output, see [standard streams](../Arem/Std/README.md#standard-streams).

Foreign action construction still defers Rust calls. Explicit pure trait
bridges are available under their separate [trust contract](traits.md).
Plain Rust callbacks return values directly; fallible callbacks return Rust
`Result` as their ordinary result. See [library callbacks](library-callables.md)
for the allocation-free native generic callable boundary.

`foreign pure` makes an explicit purity promise and calls Rust immediately.
Its result is an ordinary value, so use `let`, not `let*`:

```ocaml
open Alloc.Vec (Vec)

foreign pure clone_bytes : &Vec<U8> -> Vec<U8> = rust "core::clone::Clone::clone"
let copy (bytes : &Vec<U8>) = clone_bytes bytes
```

This bridge accepts one concrete native argument and result, including scalars,
`Str`, `String`, concrete foreign types, shared references, tuples, and `Result`
with supported types. The existing `pure foreign` spelling is also accepted.
`Unit` denotes a nullary Rust function, but its Arem argument is still evaluated.
Rust checks the declared function signature; the author is responsible for
purity. Ordinary `foreign` remains deferred and requires `IO<T>`.

## Borrowing and generic foreign declarations

A foreign signature can borrow with `&T`, an elided borrow valid only for the
Rust call, or `&'a T`, a borrow named by the lifetime `'a`. When a signature
uses named lifetimes or type variables, declare them in a generic header using
the same convention as record, binding, and foreign-type headers — lifetimes
first, with the `lifetime` keyword, then type variables:

```ocaml
foreign is_empty<lifetime 'a> : &'a String -> IO<Bool> =
  rust "std::string::String::is_empty"
foreign identity<'a> : 'a -> IO<'a> = rust "core::convert::identity"
```

Rust method paths work as ordinary foreign targets; the receiver is passed
positionally as the first argument. With a header, the declared names must
exactly match the signature's free variables: a declared parameter that is not
used, or a signature variable that is not declared, is an error. A declaration
without a header keeps the historical behavior of implicitly generalizing over
its free variables. Foreign headers accept Rust trait bounds declared without
methods, associated types, or trait parameters, such as
`Std.Encoding.Serde.DeserializeOwned`. `aremc --check` tracks the bound on
generic calls; rustc validates whether a concrete native type satisfies it.
Foreign headers do not accept outlives bounds. Rust validates the borrowing
and lifetime relationships of the mapped signature. `foreign pure` declarations
cannot have generic parameters.

An ordinary `let*` over `Core.IO` runs its continuation's action while its
local bindings are in scope, so that action may borrow those bindings for the
duration of the call. A separately constructed deferred action still cannot
escape the owner of any data it borrows.

## Generic Rust types

```ocaml
pub foreign type Maybe<'a> = rust "core::option::Option"
pub let keep (value : Maybe<'a>) : Maybe<'a> = value
```

`Maybe<T>` is opaque in Arem. It lowers to `core::option::Option<T>` in
executables and libraries, and the public declaration emits a Rust type alias.
The quoted Rust path names the type constructor; Arem supplies its lifetime
and type arguments in declaration order. Declare lifetimes first, with the
same `lifetime` keyword used in record and binding headers:

```ocaml
pub foreign type Items<lifetime 'env, 'item> = rust "core::slice::Iter"

pub let keep_items<lifetime 'env, 'item> (items : Items<'env, 'item>)
    : Items<'env, 'item> = items
```

The generated Rust alias maps directly to `core::slice::Iter<'env, T>`.
Arem checks the declared arity and lifetime arguments at each use. Rust checks
the mapped type application and prevents an iterator from outliving its
borrowed slice. Const parameters are outside this syntax.

## Allocation boundaries

Core uses Rust `core` only. Alloc may additionally use Rust `alloc`; it contains
`Alloc.List`, `Alloc.Vec`, and opt-in `Alloc.String` trait evidence. Std may use
both and the hosted Rust ecosystem. Project consumers can supply external crate
linkage.

Some [bundled Std bridges](../Arem/Std/README.md) use internal Rust adapters for
mutable Rust receivers, fixed-size arrays, or native futures. These details
stay behind the foreign declarations. Arem applications call the exposed
functions as ordinary deferred `IO`; the adapters do not extend the foreign
syntax available to applications.

Emit the portable Core.IO Rust API with:

```sh
aremc --emit-rust --no-std --bundled Core.IO -o core_io.rs
rustc --edition=2024 --crate-type=rlib core_io.rs
```

Its Rust `IO<F>` stores a concrete consuming thunk inline. `defer`, `pure`,
`bind` and `unsafe_perform_io` need neither boxing nor allocation; applications
can supply operations without a `std` dependency. The hosted Arem executable
backend uses that same marker layout with boxed thunks for general callable
values, so an arbitrary hosted program is not guaranteed allocation-free.

## Exporting a deferred action to Rust

A user library can export a `pub let` function that returns a deferred action.
For example, a hosted library can forward console output:

```ocaml
open Core.IO
open Core.Result (Result)
open Std.IO (IoError, print_line)

pub let line (message : String) : IO<Result<Unit, IoError>> =
  print_line message
```

`--emit-rust` returns an inline `IO<impl FnOnce(()) -> Result<(), std::io::Error>>`
from the generated `line` function. A separate Rust consumer can run it:

```rust
let action = generated::line(String::from("hello"));
let result: std::io::Result<()> = generated::__arem_io::unsafe_perform_io(action);
```

Calling `line` evaluates the arguments and builds the action; the write starts
only when the consumer runs it. Dropping an action does not run it. Running it
moves the action, so Rust rejects a second run. A foreign `Err` remains a native
Rust value. `--no-std` supports the same inline representation when the
dependencies and payload are portable.

An `if` or `match` can select between deferred actions with the same result
type, including `IO<Result<T, E>>`. The condition or scrutinee, any necessary
guards, and the chosen branch's action construction evaluate immediately.
The generated Rust stores that action in an inline enum and runs it only when
the returned thunk is consumed. Selection requires neither boxing nor an
allocator, and the Rust return type remains `IO<impl FnOnce(()) -> T>`.

Within a library, fully applied foreign calls, `Core.IO` helpers, and `let*`
with the standard IO instance can compose actions. An entry-module `pub foreign`
declaration also exports a deferred factory directly:

```ocaml
open Core.IO (IO)
open Core.Result (Result)

pub foreign request : U32 -> Bool -> IO<Result<U32, Bool>> = rust "host_api::request"
```

Rust callers use `generated::request(42, false)` to build an action and
`generated::__arem_io::unsafe_perform_io(action)` to run it. All arguments are
passed positionally; a single `Unit` parameter is passed as `()` to the factory
and maps to a nullary Rust target. The action owns the factory arguments.
Constructing or dropping the action makes no foreign call. `Result`, including its
error type, is preserved. Partial foreign calls and first-class foreign
function values in Arem libraries remain unsupported.

### Passing a deferred action to Arem

An owned parameter such as `(action : IO<Result<I32, Bool>>)` is emitted as
`IO<F>` with `F: FnOnce(()) -> Result<i32, bool>`. Rust callers can pass
an inline or boxed action. Passing ownership does not run the thunk, and
the parameter adds neither allocation nor a `'static` requirement. A function
can return the action, compose it with `let*`, or run it explicitly with
`unsafe_perform_io`. The caller cannot reuse the action after passing it.

### Nesting deferred actions

Direct library parameters and results can contain consecutive IO layers:

```ocaml
open Core.IO

pub let wrap (action : IO<'a>) : IO<IO<'a>> = pure action
pub let flatten (action : IO<IO<'a>>) : IO<'a> =
  let* inner = action in inner
```

Each layer has its own consuming thunk. Executing `wrap(action)` once returns
the original action without running it. A Rust consumer can run the two
layers separately, or use `flatten` to compose them into one deferred action.
This representation needs no boxing, allocation, or `'static` bound, and
preserves a native `Result<T, E>` at the innermost layer.

Rust callback parameters may also return nested actions, such as
`FnOnce<Unit, IO<IO<Result<I32, Bool>>>>`. Calling the callback constructs
its result; each action can then be run separately or composed with `let*`.

Callbacks can take nested actions as owned inputs. For example,
`FnOnce<IO<IO<I32>>, I32>` accepts a
`CallbackIO<'io, CallbackIO<'io, i32>>`, where the callback must accept
any `'io` chosen at the call site. `CallbackIO` is a boxed consuming thunk
in `generated::__arem_io`. Passing an action boxes the outer thunk without
running it; the inner action is adapted only when the outer thunk runs.
This boundary uses `alloc` and does not require `'static` captures. The
callback's return type is independent of the input's temporary `'io`
lifetime; it cannot return that borrowed input unchanged.

IO nested inside other payload containers, nested IO in foreign target
signatures, and IO parameters with elided borrowed results still require
additional lowering.

### Storing a deferred action in a record

A record can store an owned `IO<T>` in a field. Rust receives
`generated::__arem_io::BoxedIO<T>`, an `IO` containing a boxed consuming thunk.
Arem literals and updates box assigned actions without running them. Rust
callers can use `box_action` to convert an inline action for `Record::new`.
The stored thunk must own its captures or borrow only `'static` data. Running
the field consumes it, and any `Result` it returns is still a native Rust value.
This storage uses `alloc` in `no_std` builds.
