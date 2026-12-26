# Product types and tuples

OCaml-style product types use `*`. Tuple values and patterns use commas inside
parentheses:

```ocaml
let rotate (value : 'a * 'b * 'c) : 'b * 'c * 'a =
  match value with
  | (a, b, c) -> (b, c, a)

let value : I32 * Bool * String = (42, true, "owned")
```

Products are structural: no named record declaration is needed. Arity and nesting
are significant: `A * B * C`, `(A * B) * C`, and `A * (B * C)` are distinct types.
`*` binds more tightly than `->`, so `A * B -> C * D` is a function from a pair to
a pair. Use `(A -> B) * C` for a product containing a function. `&(A * B)` borrows
the entire tuple; `&A * B` is a tuple whose first element is a reference.

Tuples have at least two elements. `()` remains Unit and `(value)` remains ordinary
grouping. Singleton tuples and trailing commas are not accepted. Tuple expressions
and patterns currently require parentheses. Destructure with `match`, function
parameters, or `let*` bindings; destructuring local value bindings such as
`let (a, b) = value in body` and type aliases are separate work.

## Inference, ownership, and patterns

Types may be inferred or supplied by context, including generic constructor
arguments and record fields. Tuple elements evaluate once, left-to-right. Owned
payloads move without implicit cloning; shared tuple patterns bind shared element
references:

```ocaml
let split (value : &('a * 'b)) : &'a * &'b =
  match value with
  | (a, b) -> (a, b)
```

Tuples support nested patterns, wildcards, annotations, and guards. Exhaustiveness
tracks correlations between elements: `(true, true)` and `(false, false)` alone
do not cover a `Bool * Bool`. Duplicate binding names or mismatched arity/types
are errors. No tuple element projection syntax or automatic equality capability
is added; use patterns and the existing explicit borrowing/trait facilities.

Both Rust backends use native Rust tuples, preserving structural arity and owned
values. Scalar/generic tuple code works in no_std without alloc. Live String
layouts use alloc. Borrowed elements in named data require explicit lifetimes
in Rust libraries; see [borrowed variant payloads](library-data.md#borrowed-variant-payloads).
Tuples containing
callables or IO retain the executable backend's existing capabilities and the
library backend's existing higher-order/IO restrictions.

## Tuple-backed lists

`Alloc.List` declares:

```ocaml
pub type List<'a> = Nil | Cons of 'a * List<'a>
```

```ocaml
open Alloc.List

let values : List<String> = Cons ("first", Cons ("second", Nil))
let first (list : List<String>) : String =
  match list with
  | Cons (head, _) -> head
  | Nil -> "empty"
```

The old `Node` record is removed. `cons` accepts one owned tuple:
`cons (value, list)`. `empty`, `singleton`, borrowed `is_empty`/`length`, and
consuming `reverse` retain their contracts.

Recursive constructor payloads remain automatically boxed. Rust sees
`Cons(Box<(T, List<T>)>)` and can construct one as
`List::Cons(Box::new((head, tail)))`. Arem construction and patterns do not expose
this indirection. Nested patterns such as `Cons (_, Cons (_, Nil))` now work in
both backends. Lowering borrows payloads for pattern/guard tests before moving
them into the selected arm; failed guards do not consume owned Strings or repeat
the source guard. The existing recursion/stack limits remain unchanged.

See [Products.arem](../examples/Products.arem), [Lists.arem](../examples/Lists.arem),
and [Rust-library data APIs](library-data.md).
