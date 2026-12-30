# Currying and higher-order polymorphic bindings

Functions remain curried. A multi-argument declaration is shorthand for nested
functions, and application is left-associative:

```ocaml
let compose f g value = f (g value)
let identity value = value
let composed = compose identity identity

let number = composed 42i32
let truth = composed true
let text = composed "different types"
```

`f x y` means `(f x) y`. Types use `A -> B -> R`, which means
`A -> (B -> R)`. There is no new variadic callable type, tupled call syntax, or
uncurried source calling convention (Rust library exports remain positional).
`FnOnce<A, FnOnce<B, R>>` describes two consuming
stages; `fun once first second -> ...` builds those nested stages.

## Let-polymorphism

The checker already generalizes eligible let-bound variables and constraints.
Executable lowering now also supports polymorphic function aliases, partial
applications, and statically known returned functions, including local and
imported bindings. Each use selects concrete native argument/result types:

```ocaml
let alias = identity
let apply f value = f value
let returned = apply alias
```

Constructor aliases and generic trait-method aliases likewise specialize using
their checked identities and predicates. Source-order scopes and definition-site
captures are retained; caller shadowing does not change a function's dependencies.
Recursive aliases and partial applications over remaining declared parameters
can specialize at multiple types, using the existing recursive native factories.

Function **parameters** still have one monomorphic type per invocation. The same
let-bound `identity` may be called at different types, but `let invalid f = let
first = f true in f 42i32` is a type error. Higher-rank `forall` arguments,
and callable-kind polymorphism are not added. Ordinary numeric operator predicates
are described in [operator contracts](operators.md).
Explicit generic headers remain complete universal contracts.

## Value restriction

A strict, non-callable `let` binding has one storage type. If part of that
type is unknown at the binding, later uses in the same scope can constrain it,
but all uses share the same type variables. The compiler does not generalize
the binding or replay its initializer to obtain a value of another type.
An unresolved strict top-level binding is an error by the end of checking
its module. Explicit generic headers cannot make such a binding polymorphic.
A runtime-selected callable is likewise monomorphized at the binding site:
`let selected = if condition then identity else bump` has one concrete
callable type shared by all of its uses.

For example, `let empty = None` can be constrained to `Option<I32>` by a
later use, but the same `empty` cannot also be used as `Option<String>`.
Give the value a concrete annotation or define a function such as
`let empty (_ : Unit) = None` when each call should construct a fresh value.
Function declarations and eligible callable staging keep their existing
rules.

## Strict initialization, not re-evaluation

Polymorphic callable values use typed compile-time staging: concrete initializer
arguments and leading local bindings are emitted **once**, at the original
binding, in source/dependency order. Only the remaining callable recipe is
specialized at its uses. There is no erased runtime value interpreter.

```ocaml
open Core.IO
open Std.IO
let create f =
  let effect = unsafe_perform_io (print_line "initialize once") in
  fun value -> f value
let reusable = create identity
```

The message is printed during strict initialization, even if `reusable` is unused.
Calling it at several types never repeats that prefix. Effectful argument
expressions are also evaluated once, before the corresponding factory body.
Checking or emitting Rust does not itself execute these expressions.

Owned partial-application arguments are captured at initialization, not copied
or deferred until the first call. Lexically shadowed names are not captured just
because their spelling appears in a nested function or match pattern.

The executable backend can store a concrete local partial inline when its
callee is a known source function and the local is used only by name with all
remaining declared arguments. This does not defer or replay any supplied
argument. Returning the partial, passing it as a callback, or capturing it in
another callable uses the general boxed representation.

At a fully applied call to a known nonrecursive source function, the executable
backend can also specialize a directly called callback parameter to the
concrete Rust closure type of a named unary function or unary lambda. This
passes captureless callbacks without boxing and can keep captures inline too.
The callback can also stay inline through fully applied calls to other known
nonrecursive functions when each use in the chain calls it or forwards it to
another eligible parameter. Forwarding transfers ownership even when the
underlying Rust closure is copyable. Callback parameters that are stored,
returned, or passed through an unproven call retain the boxed convention.

For a concrete reusable unary callable with scalar or scalar-tuple inputs and
outputs, the executable backend can use a Rust `fn` pointer when the callable
body is proven captureless. Local storage used only to call the pointer and
returns from known, fully applied factories can use this representation,
including selection by `if` or `match`. Selection occurs once. A factory
result must still be consumed as a known callee; capturing and consuming
callable values retain their existing representations.

## Explicit ownership of curry stages

Ordinary arrows and `fun` promise reusable `Fn`; `FnOnce` and `fun once` consume.
Stages can be mixed explicitly:

```ocaml
let keep message = fun once ignored -> message
let saved = keep "owned"
let result = saved true
```

The `keep` function is reusable with fresh arguments. Its returned function owns
and consumes `message`. The argument of `saved` remains polymorphic until use,
without requiring an explicit concrete function annotation.

In contrast, `let choose first second = first` returns a reusable function.
Instantiating it with an owned String that it would move out on every call is
rejected by rustc; use an explicit consuming stage, references, or explicit Clone.
Staging does not bypass reusable functions' restrictions on moving definition-site
owned captures.

A polymorphic consuming **binding** is still a single consumable value, not a
factory recreated at every type. Even a capture-free `let once = fun once value
-> value` cannot be consumed twice at different types. Native non-Copy ownership
witnesses enforce this across aliases, partial applications, and higher-order
argument passing. These are implementation details, not extra source-level effects.
Captured owned values are likewise moved at binding time. Rust validates moves
and lifetimes; `aremc --check` remains a front-end type/constraint check.

## Eligibility and current limits

Staging supports statically known source functions/lambdas, aliases, constructor
and trait-method aliases, applications of known source factories, and leading
local lets with concretely representable runtime initializers.

Runtime selection of a polymorphic function (for example, `let selected =
if condition then identity else bump`) is monomorphized at the binding site:
the selected binding gets one concrete callable type shared by all of its
uses, so using it at two different types is a type error. A selection left
unconstrained by any use — a dead top-level or local binding — fails type
checking with a concrete-type diagnostic rather than emitting an
unrepresentable value. Recursive execution **during** a still-polymorphic
initializer is also
diagnosed rather than evaluated by the compiler; ordinary recursive calls after
native specialization remain supported. Staging/specialization depth is bounded
at 128 with diagnostics before output creation.

**Mutual recursion** is supported with `let rec a ... and b ...` chains at the
top level and in local scopes: `rec` applies to the whole chain, every member
is monomorphic, and later members may reference earlier ones. Each member must
carry a concrete (annotated) type — a polymorphic mutual member is diagnosed
with "mutually recursive bindings must have concrete types" rather than
specialized. A single `let rec` member keeps the existing lazy
specialization path. **Type-changing recursion** (a recursive call
instantiated at a type different from the binding's own) and **type-changing
record updates** (an update producing a different nominal type) remain
rejected: a recursive binding is monomorphic inside its own definition, and a
record update always yields the record's declared type.

Independently polymorphic stored values, polymorphic containers of functions, higher-rank
parameters, and a first-class callable data/result library ABI remain deferred.
Rust libraries now support [native Fn/FnOnce callback parameters](library-callables.md),
forwarding, and curried callback calls. The broader staging/partial-application
features above still require `--emit-rust-bin`.

See [the runnable example](../examples/HigherOrder.arem).

For bundled, source-defined helpers built on these rules, see
[`Core.Function`](function.md). It provides reusable and consuming application/
composition, owned and borrowed constants, and argument flipping without changing
Prelude contents. Arrow syntax is used where reuse is valid; required consuming
IO/Monad signatures still use explicit FnOnce layers.
