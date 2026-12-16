# Ordinary static traits

Arem now checks ordinary source-defined traits and emits concrete trait-method
calls through its typed executable backend. This is not yet generic trait-bound
inference, a Rust trait ABI, or a Core-to-Rust trait bridge.

```ocaml
trait Combine {
  type Output;
  let combine : Self -> Self -> Output
}

impl Combine for I32 {
  type Output = I32;
  let combine left right = left + right
}

let answer = Combine.combine 20i32 22
```

See [the runnable example](../examples/Traits.arem), emitted with
`aremc --emit-rust-bin`. The separate first-order library backend still rejects
trait declarations; emitting a native Rust trait API remains future work.

## Declarations and implementations

- `Self` denotes the implementing type in a trait's static function signatures.
  Traits may have zero or more associated types and static methods. Empty marker
  traits are checked, although marker bounds cannot yet be used.
- Associated types use `type Output;` or `type Wrapped<'a>;`; definitions in an
  implementation use `type Output = I32;` or
  `type Wrapped<'a> = Option<'a>;`. Multiple parameters are supported too.
  Associated types and methods may be interleaved within braces.
- Associated definitions may refer to `Self` and other associated types.
  Cycles, undeclared variables, and incorrect parameter arities are errors.
- `Self` and associated type names are scoped to their trait/implementation.
  They do not become ordinary module-level type aliases.
- Methods require function signatures and function implementations. Use
  `Unit -> Self` and `let zero _ = ...` for a nullary operation; associated
  constants, default method bodies, and receiver/dot syntax are not supported.
- Method implementations must satisfy their entire declared signature,
  including universal method type variables. Concrete signature information
  flows into checking the body, including numeric widths. A generic method may
  not silently specialize its declared type variable to `I32`.
- Ordinary implementations currently target concrete, nongeneric named types,
  including primitives and source-defined nongeneric types. Blanket and
  specialized generic targets remain unsupported. The existing
  `impl<'a> Monad for IO<'a>` associated-family path, and the legacy unary
  associated-family implementations without `Self`, are preserved separately.
- An implementation may live outside the trait or target type's module. The
  trait must be in scope: `open Traits (Combine)` brings in `Combine`.
  There is **no local-trait/local-type orphan restriction**. Duplicate
  implementations for the same resolved trait and type are errors across the
  loaded project, even if declared in different modules.
- Public trait signatures cannot expose private types. An implementation of a
  public trait for a public type also cannot expose private associated outputs.
  Implementations do not export their methods as unqualified module values.

## Concrete dispatch

Call a method as `Combine.combine left right` or, after opening its module,
`Traits.Combine.combine left right`. Existing lexical value paths take precedence
if the same qualified spelling names an ordinary imported value.

`Self` must be determined by the enclosing binding's argument/result annotations
or the call's concrete argument types. An associated output is not assumed to
uniquely identify `Self`. Numeric literals that determine `Self` but lack a type
annotation use the existing I32/F64 defaults at this binding boundary. Other
module-level literal inference remains unchanged.

```ocaml
trait Zero { let zero : Unit -> Self }
impl Zero for U8 { let zero _ = 0 }
let value : U8 = Zero.zero ()
```

Unresolved calls such as `let helper x = Combine.combine x x` receive a diagnostic
until inferred trait predicates can be generalized. The checker does not guess
`Self` just because only one implementation is loaded. Explicit binding bounds
such as `let helper<'a: Combine> ...` are still rejected by the checker.

Implementations must be checked before use, in dependency/source order. Dispatch
through the implementation currently being checked (including forward or mutual
trait-method recursion) is not supported yet. Ordinary `let rec` method bodies
can recurse through their own lexical function name.

Concrete method values support partial application, higher-order calls, and
polymorphic method parameters. Resolved method identities retain definition-site
scopes under later trait shadowing. Executable lowering preserves private captures
from implementation modules, cloning immutable captures for reusable closures.
It uses the existing native typed closures and specialization, not dynamic trait
objects or an erased-value interpreter. Methods and ordinary source functions
share the same purity and deferred-IO rules.

## Next stages

The [numeric-trait plan](numeric-traits.md) still requires generalized predicates,
explicit bound checking, Core arithmetic/ordering APIs, and Rust trait bridges.
Rust bridge syntax, associated-output constraints, borrowing, supertraits, and
the purity contract for arbitrary Rust implementations remain design questions.
Ordinary pure Arem methods do not authorize arbitrary Rust calls outside IO.
