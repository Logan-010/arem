# Core.Function

`open Core.Function` provides source-defined higher-order helpers without extra
effect privileges. It is explicitly imported rather than added to the default
Prelude.

| Binding | Contract |
| --- | --- |
| `identity value` | Return the argument unchanged; reusable with fresh arguments. |
| `apply function value` | Apply a reusable arrow-typed callback; its partial is reusable. |
| `apply_once function value` | Apply a `FnOnce` callback; its partial is consuming. |
| `compose outer inner value` | Call `inner`, then `outer`; both callbacks and the completed composition are reusable. Supplying `inner` consumes the intermediate partial. |
| `compose_once outer inner value` | Compose consuming callbacks; the intermediate partial and completed function are consuming. |
| `constant value ignored` | Return the captured value once, without requiring Clone. |
| `constant_ref reference ignored` | Repeatedly return a captured shared reference; the owner must remain alive. |
| `flip function second first` | Reverse two arguments of a reusable curried callback. The two returned curry stages are consuming, permitting owned saved arguments. |

```ocaml
open Core.IO
open Std.IO
open Core.Function

let transformed = compose identity identity
let saved = constant "Core.Function"

let main : IO<Unit> =
  if transformed true && apply identity 42i32 = 42 then
    print_line (saved ())
  else pure ()
```

See [the runnable example](../examples/Function.arem). The executable backend
supports the partials and returned functions above. Fully applied helpers now
also emit as [native Rust-library callback APIs](library-callables.md), including
the complete alloc-free Core.Function module in no_std mode.
They are bundled with the compiler, so no local `Core/Function.arem` is needed.

## Why a reusable composition has a consuming intermediate stage

A reusable callback is still an owned function value. For
`let partial = compose outer`, `partial` owns `outer`. Supplying `inner` transfers
both callbacks into the completed function. Repeating that transfer would require
cloning a callback, so the intermediate stage is explicitly `FnOnce`.

The completed function calls its stored callbacks by borrowing them, so it is
reusable. Inferred types describe this distinction:

```text
compose : ('a -> 'b) -> FnOnce<'c -> 'a, 'c -> 'b>
```

Do not call `partial` twice; create another partial with fresh callback arguments
when needed. `compose_once` handles consuming callbacks instead. Ordinary arrows
and `FnOnce` are not silently coerced, and no callback or owned argument is cloned.

`constant` similarly returns a consuming partial because its captured value may
be an owned String. Use `constant_ref &value` to produce a reusable borrowed
constant instead, or clone explicitly in a reusable callback. Reuse and escaping
borrows remain subject to rustc's ownership/lifetime checks; `--check` only runs
the front-end type checker.

## Evaluation and polymorphism

Supplying arguments is strict and left-to-right. Constructing a composition does
not invoke either callback; applying the completed composition invokes inner
before outer. Returning or composing IO actions does not execute them.

The executable backend can store a concrete `compose` or `compose_once` with
two statically known unary source callbacks in an inline closure. This applies
when the completed composition is called immediately or bound locally and used
only as a callee. Escaping compositions and polymorphic bindings retain their
general lowering.

Eligible aliases and partial applications remain let-polymorphic, including when
exported through another module. For example, `let transformed = compose identity
identity` can be called at Bool, I32, or String independently. The runtime arguments
and initializer prefixes are still evaluated once. Generic consuming partials are
single consuming bindings even when their argument types are polymorphic.

Function parameters remain monomorphic per invocation; these helpers do not add
higher-rank types or callable-kind polymorphism. See [higher-order semantics](higher-order.md).

## Arrow syntax cleanup

Arrow syntax is preferred wherever the implementation supports reuse. The runner
in `examples/Callables.arem` now has the type
`FnOnce<String, IO<Unit>> -> IO<Unit>`: the runner is reusable, while each supplied
callback may consume its own captures.

Remaining nested FnOnce annotations in `Core.IO` and `Core.Monad` are not redundant
multi-argument syntax. IO bind's partial owns its first action; its continuation
may itself be consuming. Ordinary arrows cannot replace those layers without
changing their contracts.

The consuming stages in arithmetic/ordering bridges and `examples/Recover.arem`
also remain necessary for owned operands or captured Strings. No new arrow
notation or reinterpretation of `->` is introduced by this cleanup.
