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
  runtime. Scalar/callback-only no_std code can be alloc-free with the default
  Prelude.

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

Anonymous closures and nonrecursive local functions can be passed to callbacks
or invoked locally. Their types may refer to enclosing generic parameters, but
the library does not specialize independently polymorphic local bindings.
Reusable closures cannot move owned captures out of their bodies. `fun once`
closures consume even when capture-free or when all captures are Copy.

### Named partial applications

Inside a library function, a statically resolved named function can be
partially applied and stored or called locally:

```ocaml
let keep value = fun once (_ : Unit) -> value
pub let run value =
  let saved = keep value in
  saved ()
```

Arguments and strict initializer prefixes run at their original curry stages,
once per application. Imports keep their definition-site names. A reusable
partial can own a Rust callback and borrow it on repeated calls; a consuming
partial moves its captures and may be invoked only once. No boxing is required.
Local generic partials may need annotations to select a single checked type.
Partials of functions with [outlives bounds](library-data.md#outlives-bounds-on-functions)
retain those bounds and can return single-stage closures with a named borrowed
result. Their specialized bounds must use named lifetimes.

Fully applied Core.Function combinators now emit as Rust-library APIs, as do
Core.Option's higher-order map/and_then helpers. Their native Rust callback
bounds preserve their existing inferred or annotated kinds; this milestone does
not change a reusable source callback into FnOnce merely because one path calls
it only once.

Pure Rust callbacks return values directly, including native Rust `Result` when
the result type calls for it. A callback can also return
[nested IO actions](ffi.md#nesting-deferred-actions); each layer has an
independent native thunk type. The callback call constructs the action, and
running the outer action does not run its inner action. A callback can also
accept a nested action; those inputs use the
[boxed callback boundary](ffi.md#nesting-deferred-actions) and may capture
non-`'static` borrows. A Rust callback's Fn bound is not a purity
proof: Rust hosts must honor Arem's purity contract. Rust panics remain panics.

## Returning closures from Rust-library exports

A function can return a single-stage closure using Rust's `impl Fn` or
`impl FnOnce`. This works in hosted and `no_std` libraries without boxing.

```ocaml
pub let increment (offset : I32) : I32 -> I32 = fun value -> offset + value
pub let keep value : FnOnce<Unit, 'a> = fun once _ -> value
```

Rust callers use `increment(1)(41)` or save the result for reuse. Calling
`keep(value)` transfers ownership to the returned closure, which can be called
once even when `value` is Copy. Captures may borrow from the caller for an
ordinary Rust lifetime. Rust rejects an escaping borrow and rejects an `Fn`
closure that moves an owned capture out.

A callable result annotation preserves a separate return stage where a
contiguous literal would otherwise be uncurried. Unannotated contiguous
literals keep their positional Rust API. If a strict prefix must run before a
closure is returned, the compiler can infer the return stage; that prefix runs
during the factory call. Arem calls still use standard curried syntax.

### Returning two callable stages

A library can also return a statically known closure that itself returns one
closure:

```ocaml
pub let build (offset : I32) : I32 -> FnOnce<I32, I32> =
  fun first -> fun once second -> offset + first + second
```

Rust callers can use `build(1)(2)(39)` or save either stage. The outer stage
above is reusable; each inner stage is consuming. In a chained call the factory
and the first stage run before evaluation of the following stage's argument.
Each stage retains its own `Fn` or `FnOnce` contract, including `FnOnce` stages
whose captures happen to be Copy. The generated API uses the outer closure's
associated type to expose the next closure, with no allocation or dynamic
dispatch.

### Selecting a callable

An `if` or `match` can select a one- or two-stage callable. All branches must have
the same Arem signature and callable kind, but their native Rust closure
types and captures can differ.

```ocaml
pub let choose flag (first : I32 -> I32) (second : I32 -> I32) =
  if flag then first else second
```

The condition or scrutinee, guards, and the chosen branch's construction
evaluate once, before the first call. The compiler stores the selected callable
in an inline enum. For two stages, calling the first stage runs the chosen
branch's first closure and stores its returned closure in another inline enum;
selection is never repeated. Each returned `Fn` borrows its choice, and each
`FnOnce` consumes it. The selected value can also be bound or called locally.

## Remaining limits

- [Single-stage record fields](library-data.md#callable-record-fields) use boxed
  storage. Returns with more than two callable stages, explicit borrows in the
  first input or final output of a two-stage return, standalone explicit
  borrowed callback outputs still lack a library representation.
  Ordinary opaque Rust type parameters may still carry Rust callable values;
  this does not create a first-class structural Arem callable representation.
- Closures returned by exports cannot take callable arguments. Native trait method callback
  contracts remain separate work. Single-stage record fields can name an
  [explicit environment lifetime](library-data.md#callable-record-fields).
- Curried named function values and first-class trait methods/constructors still
  need adapters. Fully apply them or forward a method through a unary function.
- Local polymorphic callable aliases need concrete annotations; a
  runtime-selected local callable is instead monomorphized at the binding
  site, and a selection left unconstrained by any use fails type checking.
  Library emission does not replay its initializer or invent higher-rank
  parameters.
- Recursive local functions, cyclic partial expansion, and partials whose
  remaining parameters require a first-class callable layout are not enabled.
  Fully applied exports retain their positional Rust ABI.

Tests: `bin/aremc/tests/library_callables.rs` compiles separate hosted/no_std Rust
consumers, whole bundled Core.Function/Core.Option libraries, native ownership
failures, non-static environments, curried evaluation order, and diagnostics
before output creation. Executable higher-order support remains unchanged.
