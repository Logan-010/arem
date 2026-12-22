# Ordinary static traits

Arem now checks ordinary source-defined traits and emits concrete trait-method
calls through its typed executable backend. The checker also infers generic
ordinary-trait bounds and associated projections. Generic dispatch specializes in
executables, and explicit pure Rust bridges are supported. Emitting a native Rust
trait ABI remains future work.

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
`aremc --emit-rust-bin`. The first-order library backend also supports ordinary
static [native Rust trait contracts](library-traits.md), including associated
outputs, generic associated types, and pure Rust bridges.

## Declarations and implementations

- `Self` denotes the implementing type in a trait's static function signatures.
  Traits may have zero or more associated types and static methods. Empty marker
  traits and their bounds are checked.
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
  Callable parameter types also flow from the signature before the body is
  checked: `let run action = action 41` can implement a method declared as
  `FnOnce<Self, Self> -> Self` for `I32`, without annotating `action` again.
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

Calls such as `let helper x = Combine.combine x x` now infer an ordinary trait
predicate rather than guessing a concrete `Self`. Executable emission specializes
generic dispatch and normalizes associated projections using checked implementations.
Unused generic function definitions need not be lowered.

Implementations must be checked before use, in dependency/source order. Dispatch
through the implementation currently being checked (including forward or mutual
trait-method recursion) is not supported yet. Ordinary `let rec` method bodies
can recurse through their own lexical function name.

Concrete method values support partial application, higher-order calls, and
polymorphic method parameters. Resolved method identities retain definition-site
scopes under later trait shadowing. Executable lowering preserves private captures
from implementation modules, borrowing non-Copy definition-site captures without hidden clones.
It uses the existing native typed closures and specialization, not dynamic trait
objects or an erased-value interpreter. Methods and ordinary source functions
share the same purity and deferred-IO rules.

## Generic bounds and associated projections

```ocaml
let combine<'a: Combine> (left : 'a) (right : 'a) : Combine.Output<'a> =
  Combine.combine left right
```

The checker infers bounds for unannotated definitions and carries them through
local lets, higher-order uses, recursive functions, and source imports. Each use
instantiates its own predicates. Captured monomorphic requirements remain tied
to their enclosing binding, even when a constrained local helper is unused.

Explicit generic headers are **complete contracts**, not hints: every trait
operation on a declared parameter must be justified by its bounds. The checker
does not silently add constraints, specialize a universal parameter to a concrete
type, merge distinct parameters, or generalize a captured monomorphic variable.
Use `+` for multiple bounds. Even unused marker bounds are checked at call sites.
An explicit header must declare the annotation variables it introduces; its
parameters scope over local annotations. Unbounded headers such as
`let identity<'a> (x : 'a) : 'a = x` are supported too.

Name associated projections with `Combine.Output<'a>` or
`Wrap.Wrapped<'self, 'value>`: the **first argument is Self**, followed by the
trait parameters, then the associated type's own parameters. Qualification follows ordinary trait scope,
for example `Library.Combine.Output<'a>`. Projections normalize using the
concrete implementation once Self is known. They currently appear in value
binding signatures, not type declarations, foreign signatures, or trait
supertrait contracts.

Projections are not injective. A result type alone does not identify Self, and
matching projected types does not imply equal type arguments. Ambiguous
constraints and unproven generic associated equalities are errors; associated
equalities can be declared in a bound such as `Add<'rhs, Output = 'out>`.
Explicit parameters used only in
undetermined projections cannot be selected by a caller. Public signatures may
not hide private traits in bounds or projected types.

Inferred predicates may constrain a projected result, for example requiring
`Step` for `Combine.Output<'a>`. Inline explicit headers currently name bounds
on parameters only; compound projected-type bounds still need source syntax.

`aremc --check` displays normalized types and canonical constraints, for example:

```text
combine : 'a -> 'a -> Module.Combine.Output<'a> where 'a: Module.Combine
```

The printed `where` suffix is a diagnostic display, not new source syntax.

Associated-type normalization is bounded: at most 128 nested alias expansions or
128 nested executable projection expansions are supported. Excessive alias chains
produce a diagnostic at the implementation, including when checking or emitting
through the CLI; emission does not create an output file on failure. Executable
projection cycles identify the repeated projection, while noncyclic chains that
exceed the budget report a normalization-limit diagnostic. Ordinary type nesting
and independent repeated projections do not consume this expansion budget.

Check [the constrained example](../examples/Constrained.arem) with:

```sh
cargo run -p aremc -- --check examples/Constrained.arem
```

The Rust library backend emits ordinary static traits, bounds, and
[generic associated types](library-traits.md#generic-associated-types-and-monad).
Implementation methods cannot add undeclared generic method bounds. An explicit
Monad bound can select `Monad.pure` through its projected result. A projected
input action can also identify the family and infer a bound for `let*`.
[Operator syntax](operators.md) now infers
ordinary arithmetic/comparison predicates and associated outputs. Generic
numeric literal conversions remain separate work; primitive literal
widths/defaulting are preserved.

## Pure Rust trait bridges

```ocaml
pure foreign trait Add<'rhs> = rust "core::ops::Add" {
  type Output;
  let add : Self -> FnOnce<'rhs, Output>
}
foreign impl Add<I32> for I32 { type Output = I32 }
let add<'a: Add<'b>, 'b> (left : 'a) = fun once (right : 'b) -> Add.add left right
```

Trait arguments are explicit, with no defaults. A projection such as
`Add.Output<'self, 'rhs>` puts Self before trait parameters. Method names default
to their Rust spelling; append `= rust "lt"` to rename a method. A single
`Unit -> Self` signature adapts a nullary Rust method such as `Default.default`.

`pure` promises that the selected implementations are pure; it is not a Rust
purity proof or an `unsafe` block. Rust validates implementation evidence,
associated types, and adapters even when they are unused. The trait must be in
scope, but evidence need not be local to the trait or target type.

Bundled bridges include `Core.Clone`, `Core.Ops`, `Core.Cmp.PartialOrd`, and
`Core.Cmp.Ord`. Floats have partial-order evidence, not total-order evidence.
See [native ownership and bridge limits](ownership-revision.md) for the current
reference, target-type, and lifetime restrictions. Supertraits and equality
bounds on generic associated types remain future work.
