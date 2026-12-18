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

Trait parameters, non-generic associated types, generic static methods, concrete
dispatch, inferred predicates, explicitly bounded functions, and imported helpers
retain their checked identities. Implementation bodies keep their definition-site
environment. Traits referenced by live generic functions and their implementations
are emitted transitively; unused dependency traits need not be lowered.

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
fails in rustc rather than disappearing through reachability pruning. Concrete
foreign type paths are also available in function contracts and public aliases.

## Current limits

- Generic associated types (including the Monad action family) still need library
  lowering. A live unsupported trait receives a diagnostic before output is written.
- Contiguous returned function literals can be fully applied as positional Rust
  arguments, including consuming stages. Generated closures still enforce their
  Fn/FnOnce capture contracts; uncurrying never supplies hidden clones or changes
  a reusable closure into a consuming one. Strict initializer prefixes are not
  replayed or flattened. [Native Fn/FnOnce callback parameters](library-callables.md)
  now work; first-class callable data and general partial application remain separate work.
- Borrowed field layouts and ambiguous borrowed results still need explicit
  lifetime relationships. Rust validates supported borrowing and native moves.
- IO exports and strict top-level value initialization remain unsupported in the
  library backend; neither is silently discarded.
- [Operator predicate inference](operators.md) and [Ord-generic Core.Cmp /
  Prelude min/max](comparison.md) now work. Core.Num helper generalization
  remains separate work.

Validation lives in `bin/aremc/tests/library_traits.rs`, including compiled rlibs,
separate consumers, no_std, false evidence, associated outputs, and ownership.
