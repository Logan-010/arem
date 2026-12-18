# Deferred IO and Rust interoperability

`IO<T>` marks a deferred, consuming action that returns `T`. Constructing or
sequencing an action does not run it. A hosted executable runs `main : IO<Unit>`
after its strict initializers. `unsafe_perform_io` explicitly crosses the purity
boundary; its caller is responsible for the safety of that use.

## Monad bind sugar

`Core.IO` defines `defer`, `pure`, `bind`, and `unsafe_perform_io` in ordinary
Arem source. `let* value = action in body` dispatches through the source-defined
`Core.Monad.Monad` instance of the action type. It neither performs the action
early nor short-circuits a returned `Err`.

## Foreign calls and errors

```ocaml
open Core.IO
open Core.Result
open Std.IO

foreign write_file : String -> FnOnce<String, IO<Result<Unit, IoError>>> =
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

Foreign action construction still defers Rust calls. Explicit pure trait
bridges are available under their separate [trust contract](traits.md).
Plain Rust callbacks return values directly; fallible callbacks return Rust
`Result` as their ordinary result. See [library callbacks](library-callables.md)
for the allocation-free native generic callable boundary.

## Allocation boundaries

Core uses Rust `core` only. Alloc may additionally use Rust `alloc`; it contains
`Alloc.List` and opt-in `Alloc.String` trait evidence. Std may use both and the
hosted Rust ecosystem. Project consumers can supply external crate linkage.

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
General Arem IO exports from user-defined Rust libraries are still separate work.
