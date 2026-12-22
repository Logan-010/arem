# Rust-library trait contracts

`aremc --emit-rust` now preserves ordinary trait constraints instead of rejecting
or erasing them. The same first-order contracts work with `--no-std`.

```ocaml
pub trait Combine {
  type Output;
  let combine : Self -> Self -> Output
}
impl Combine for I32 {
  type Output = Bool;
  let combine left right = left < right
}
pub let combine left right = Combine.combine left right
```

Rust receives a public `Combine: Sized` trait, its `i32` implementation, and a
generic `combine<T: Combine>(left: T, right: T) -> T::Output` function. Methods
are static associated functions with uncurried positional arguments. Public
entry-module traits are re-exported under their Arem names. Rust consumers can
implement them for their own sized types, including owned non-Clone types.
This is a Rust source API, not a stable binary ABI.

Trait parameters, associated types, generic static methods, concrete
dispatch, inferred predicates, explicitly bounded functions, and imported helpers
retain their checked identities. Implementation bodies keep their definition-site
environment. Traits referenced by live generic functions and their implementations
are emitted transitively; unused dependency traits need not be lowered.

## Generic associated types and Monad

Source traits can declare type-parameterized associated types. For example,
`Wrap.Wrapped<'s, 'tag, 'a>` lowers to `<S as Wrap<Tag>>::Wrapped<A>`:
`Self` comes first in Arem, followed by trait arguments and associated type
arguments. Source implementations emit matching Rust associated type definitions.

`aremc --emit-rust --no-std --bundled Core.Monad -o core_monad.rs` exports a
native Rust `Monad` trait with this contract:

```rust
pub trait Monad: Sized {
    type Action<T>;

    fn pure<T>(value: T) -> Self::Action<T>;
    fn bind<A, B, F>(action: Self::Action<A>, next: F) -> Self::Action<B>
    where
        F: FnOnce(A) -> Self::Action<B>;
}
```

Rust consumers can implement the bundled trait for their own types and pass
consuming continuations. Arem library functions can use `let*` with a concrete
source Monad implementation. A library can also write an explicit Monad bound
to call `Monad.pure`:

```ocaml
open Core.Monad

pub let lift<'m: Monad, 'a> (value : 'a) : Monad.Action<'m, 'a> = Monad.pure value
```

The return projection selects the declared `'m` bound. The payload type
comes from the value passed to `pure`. A Rust consumer specifies the Monad
implementation when calling the export, for example `generated::lift::<Wrap<()>, _>(42)`
if the Arem library defines and exports a `Wrap` implementation. Rust cannot
infer `Self` from the projected result alone.

Arem callers select a concrete implementation with an action projection in a
binding or expression annotation. For example, an executable can use:

```ocaml
open Core.IO
open Core.Monad

let main : Monad.Action<IO<Unit>, Unit> = lift ()
```

`Monad.Action<IO<Unit>, Unit>` selects `IO<Unit>` as `Self` and normalizes to
`IO<Unit>`. An annotation with the carrier type alone, such as `IO<Unit>`,
does not select `Self`. Source Monad instances with native action layouts
can also be selected in generated libraries. Library `Core.IO` uses its
[inline thunk API](ffi.md#exporting-a-deferred-action-to-rust) rather than a
native `Monad` implementation.

Generic `let*` uses the same explicit bound for the input action and the
continuation result:

```ocaml
pub let sequence<'m: Monad, 'a, 'b>
  (action : Monad.Action<'m, 'a>)
  (next : FnOnce<'a, Monad.Action<'m, 'b>>) : Monad.Action<'m, 'b> =
  let* value = action in next value
```

The library calls Rust's `Monad::bind` with a consuming continuation. The
instance decides whether to invoke it, so an instance that short-circuits
can skip the continuation. The bound can also be inferred from an input
action that names a single generic family:

```ocaml
pub let rewrap (action : Monad.Action<'m, 'a>) =
  let* value = action in Monad.pure value
```

The compiler infers `'m: Monad`; it does not infer `Self` from an associated
result type. An input such as `Monad.pure value` with no selected family is
ambiguous, and the continuation cannot switch to an unrelated family.
Explicit generic headers still require their bounds to be written.
Foreign trait bridges with generic associated types remain separate work.

## Pure Rust bridges

```ocaml
pub pure foreign trait Add<'rhs> = rust "core::ops::Add" {
  type Output;
  let add : Self -> FnOnce<'rhs, Output>
}
foreign impl Add<I32> for I32 { type Output = I32 }
pub let add left right = Add.add left right
```

Rust receives native `core::ops::Add` bounds and qualified calls, including its
associated `Output`. Method renames and Unit-to-nullary mappings are preserved.
All argument expressions evaluate once, left-to-right; nullary mappings still
evaluate their explicit Unit argument. Rust consumers may instantiate exported
generics with additional types satisfying the Rust bound without needing Arem
evidence for those host-only instantiations. The explicit `pure foreign trait`
declaration remains a trust contract for those implementations.

Every explicit `foreign impl` is validated in generated Rust, even when unused.
Evidence includes associated-type equalities and adapters checking method
signatures, not just the existence of the Rust trait. False evidence therefore
fails in rustc rather than disappearing through reachability pruning.
[Opaque foreign types](ffi.md#generic-rust-types) can carry positional lifetime
and type arguments in function contracts and exported Rust aliases.

## Trait methods with initialized state

If an Arem implementation reads initialized state, directly or through a
helper, the generated Rust trait method takes `&Instance` before its usual
arguments. The argument belongs to that method's contract across all its
implementations. Other methods on the same trait keep their original Rust
signatures.

```ocaml
pub trait Label {
  let label : Self -> &String
}

let title = "ready"
impl Label for Bool { let label _ = &title }
pub let read value = Label.label value
```

```rust
let instance = generated::__arem_initialization::initialize();
let direct: &String = <bool as generated::Label>::label(&instance, true);
let through_arem: &String = instance.read(true);
assert!(core::ptr::eq(direct, through_arem));
```

The implementation borrows the selected instance's slots. Calling a method
does not rerun initialization or clone those slots, and the borrow cannot
outlive the instance. Generic Arem calls, including `let*` through a stateful
native `Monad.bind`, forward that same instance through helpers and trait
implementations. A public function that needs the instance becomes an instance
method. This also works with Rust implementations of the generated trait.

A strict initializer cannot use a call that needs the whole instance before
it exists. A concrete, fully applied Arem call can instead pass only the slots
that have already been initialized.

## Current limits

- Contiguous returned function literals can be fully applied as positional Rust
  arguments, including consuming stages. Generated closures still enforce their
  Fn/FnOnce capture contracts; uncurrying never supplies hidden clones or changes
  a reusable closure into a consuming one. Strict initializer prefixes are not
  replayed or flattened. [Native Fn/FnOnce callback parameters](library-callables.md)
  now work; first-class callable data and general partial application remain separate work.
- Borrowed field layouts and ambiguous borrowed results still need explicit
  lifetime relationships. Rust validates supported borrowing and native moves.
- [Strict library initialization](library-data.md#strict-library-initialization)
  is explicit. Functions that read this state are instance methods; trait
  implementations cannot capture initialized state.
  Direct owned [IO parameters](ffi.md#passing-a-deferred-action-to-arem)
  use generic thunks.
- [Operator predicate inference](operators.md), [Ord-generic Core.Cmp /
  Prelude min/max](comparison.md), and [Signed-generic Core.Num helpers](numeric-traits.md#signed-magnitude-and-sign) work.

Validation lives in `bin/aremc/tests/library_traits.rs`, including compiled rlibs,
separate consumers, no_std, false evidence, associated outputs, and ownership.
