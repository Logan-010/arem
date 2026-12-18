# Native Rust-library callback parameters

`aremc --emit-rust` now supports reusable and consuming callback parameters using
ordinary Rust generics. This also works with `--no-std`.

```ocaml
pub let apply function value = function value
pub let apply_once (function : FnOnce<'a, 'b>) =
  fun once value -> function value
```

The Rust API is equivalent to:

```rust
pub fn apply<A, B, F: Fn(A) -> B>(function: F, value: A) -> B;
pub fn apply_once<A, B, F: FnOnce(A) -> B>(function: F, value: A) -> B;
```

Exports retain the existing positional, fully applied Rust calling convention.
Callback parameters themselves retain Arem's unary, curried calling convention.
Unit is an actual `()` argument: use `|()| ...`, not a nullary `|| ...` callback.
Each parameter has its own Rust callable type, so two callbacks with identical
Arem signatures may have different captures and concrete Rust closure types.

## Ownership and lifetimes

- Callbacks are passed by value. Calling Fn borrows its receiver; calling FnOnce
  consumes it. Aliasing or forwarding either callable value still moves it.
- No Clone/Copy, Send/Sync, or `'static` bound is silently added. Borrowed Rust
  environments and non-Clone owned captures work within their ordinary lifetimes.
- Generated bodies cannot invoke a FnOnce parameter twice, even if a particular
  Rust caller supplies a Copy callable. Mutable-only or consuming-only closures
  cannot satisfy Fn.
- Rust validates captures, reference escapes, and native moves. Generic callback
  outputs can carry borrowed Rust values without forcing a `'static` lifetime.
  A simple explicit borrowed result can use Rust's single-reference-input
  elision. Ambiguous or input-independent borrowed result signatures receive
  diagnostics; explicit named Arem lifetime relationships remain separate work.
- Callback parameters do not use Box, dynamic dispatch, or the executable
  runtime. Scalar/callback-only no_std code can be alloc-free after opting out
  of unrelated Prelude dependencies.

Curried callback results retain each stage's contract. For example, a parameter
of type `A -> FnOnce<B, C>` produces native bounds equivalent to
`F: Fn(A) -> G, G: FnOnce(B) -> C`. A call `f first second` invokes the first
stage before evaluating `second`; the result stage may also be saved in a local
binding and called there. No first-class boxed layout is needed for this flow.

## Source interoperability

Parameters can be called repeatedly as permitted by their kind, forwarded through
ordinary/imported functions, and used with existing generic operator predicates
and associated outputs. Unary named Arem functions can be passed as Rust function
items; reachability retains their definition-site helpers. Local aliases of
callback parameters retain their native ownership.

A named generic helper returning an opaque value can be immediately followed by
callback calls when that value is a callable at the call site: `identity f value`
and `apply f first second` preserve the prefix call before following arguments.

Fully applied Core.Function combinators now emit as Rust-library APIs, as do
Core.Option's higher-order map/and_then helpers. Their native Rust callback
bounds preserve their existing inferred or annotated kinds; this milestone does
not change a reusable source callback into FnOnce merely because one path calls
it only once.

These are **pure, infallible Rust callback contracts**, not automatic adapters to
the executable/foreign-call runtime's fallible `Outcome` ABI. IO exports, typed
exception transport across library callbacks, and effectful source functions
remain unsupported in this backend. A Rust callback's Fn bound is not a purity
proof: Rust hosts must honor Arem's purity contract. Rust panics remain panics.

## Remaining limits

- Arem signatures explicitly exposing callable results/data, and runtime merging of
  different callable values still need a library representation. Calling different
  callbacks in scalar-result branches is supported; selecting a callback value
  first and then calling it receives a diagnostic.
  Ordinary opaque Rust type parameters may still carry Rust callable values;
  this does not create a first-class structural Arem callable representation.
- Explicit callbacks taking callable arguments, native trait method callback
  contracts, and borrowed callable layouts remain separate work.
- Curried named function values and first-class trait methods/constructors still
  need adapters. Fully apply them or forward a method through a unary function.
- Local polymorphic callable aliases need concrete annotations; library emission
  does not replay their initializer or invent higher-rank parameters.
- Anonymous/local source functions and general library partial applications are
  not enabled. Contiguous returned source literals can still be fully applied
  through the existing uncurrying support.

Tests: `bin/aremc/tests/library_callables.rs` compiles separate hosted/no_std Rust
consumers, whole bundled Core.Function/Core.Option libraries, native ownership
failures, non-static environments, curried evaluation order, and diagnostics
before output creation. Executable higher-order support remains unchanged.
