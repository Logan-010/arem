# Generic libraries, matching, and recursive data

`--emit-rust` supports first-order functions with unconstrained type parameters,
generic records and algebraic types, and pattern matching. The same subset works
with `--no-std`. Ordinary static trait bounds and pure Rust bridges now have
[native library contracts](library-traits.md), including generic associated
types. See also [higher-order exports](library-callables.md).

## Rust-facing contracts

```ocaml
pub type Pair<'a, 'b> = { pub left: 'a; pub right: 'b }
pub type Maybe<'a> = Nothing | Just of 'a

pub let identity value = value
pub let swap (pair : Pair<'a, 'b>) : Pair<'b, 'a> =
  match pair with
  | { left = left; right = right } -> { left = right; right = left }
```

Rust receives ordinary generic functions and nominal generic structs/enums.
It can instantiate the same function with unrelated types, including owned values
that do not implement Clone. No Clone or Copy bound is inferred to make repeated
moves compile: ownership errors remain rustc errors. Function arguments are still
uncurried positional arguments at the Rust boundary; source calls remain curried
and must be fully applied for library lowering.

Entry-module public types are exported under their Arem names. Nonopaque records
provide `Type::new(...)` in declaration-field order, with only individually `pub`
fields public. Nonopaque algebraic types expose their named Rust enum variants.
Opaque algebraic types use sealed wrappers, not public payload fields or variants.
These are Rust source APIs, not stable binary layouts or C-compatible ABIs.

Unused type parameters are represented with PhantomData. Generic enums may have
an internal uninhabited marker variant; external Rust matches can include a
wildcard for implementation details. No extra source constructor is introduced.

## Strict library initialization

A Rust library with concrete scalar, `String`, owned tuple, owned record, or
owned algebraic top-level values exposes `__arem_initialization::initialize()`. Call it to
evaluate the values, including
unused ones, in dependency order and then in source order within each module.
Loading the Rust library does not run them. Each call constructs a separate
instance; public entry-module values are available as methods on that instance.

```ocaml
let base = 40i32
pub let answer = base + 2
```

```rust
let instance = generated::__arem_initialization::initialize();
assert_eq!(instance.answer(), 42);
```

Accessors read the initialized value without evaluating its initializer again.
Initializers can use earlier values and call functions that read initialized
slots. Exported functions that read those slots, directly or through a helper,
are methods on the instance. Context-free exports remain ordinary Rust
functions. Boolean, character, numeric, and Unit slots are read by value.
Each `String`, tuple, record, or algebraic slot is owned by the instance. Its accessor returns
a shared reference, and functions that capture the slot receive a shared
borrow. Neither path clones the value or reruns its initializer. The borrow
cannot outlive the instance. Initialized tuples can nest any supported slot
types. Initialized tuples, records, and algebraic values must have concrete
types with no borrowed data or lifetime parameters. Match a tuple or algebraic
slot by reference to read its elements or payload without moving them.
If an initializer panics, no instance is returned. Other owned layouts and
first-class use of functions that read initialized state require additional
lowering. [Native trait methods](library-traits.md#trait-methods-with-initialized-state)
can borrow the same instance.

## Borrowed record fields

Put `lifetime 'name` before any type parameters and use `&'name T` for a
borrowed field. Use the declared lifetime name in the record's type arguments.

```ocaml
pub type View<lifetime 'env, 'a> = { pub value: &'env 'a }

pub let view<lifetime 'env, 'a> (value : &'env 'a) : View<'env, 'a> =
  { value = value }
```

The Rust library exports `View<'env, T>`; its `new` constructor and the
generated `view` function preserve the input borrow in the result. Rust
consumers can use the record while that borrow is valid. Rust rejects a
record that would outlive the borrowed value. `aremc --check` checks the
lifetime names and their use; rustc checks the actual borrow.

The executable backend also supports named borrowed record fields.

## Borrowed variant payloads

Algebraic types use the same lifetime syntax in both backends:

```ocaml
pub type View<lifetime 'env, 'a> = Present of &'env 'a | Absent

pub let view<lifetime 'env, 'a> (value : &'env 'a) : View<'env, 'a> =
  Present value
```

The generated Rust enum retains the payload's lifetime. A payload can use
multiple independent lifetimes, including in a tuple. Matching an owned enum
extracts the references with their original lifetimes, and rustc rejects any
use that would outlive their owners. Rust-library payload layouts require
named lifetimes for explicit references.

## Outlives bounds on data

Record and algebraic type declarations can constrain one lifetime or type
parameter to outlive a named lifetime:

```ocaml
pub type View<lifetime 'owner: 'view, lifetime 'view, 'a: 'view> = {
  pub owner: &'owner I32;
  pub view: &'view I32;
  pub item: 'a
}
```

Here `'owner: 'view` requires the owner borrow to last at least as long as
the view borrow, and `'a: 'view` requires the same of any borrow in the item
type. Use `+` to name more than one lifetime on the right of a bound. Both
backends emit the bounds as Rust `where` clauses; rustc checks them at use sites.
For foreign types, declare the bounds on the mapped Rust type.

### Outlives bounds on functions

A module-level function can declare the same outlives bounds. A type parameter
can combine trait and outlives bounds, for
example `'a: Copy + 'env` when `Copy` is in scope.

```ocaml
pub let shorten<lifetime 'long: 'short, lifetime 'short>
    (value : &'long I32) (_ : &'short I32) : &'short I32 =
  &( *value)
```

The function explicitly reborrows `value`. Its Rust signature includes a
constraint equivalent to `where 'long: 'short`, which rustc checks in the
generated body and at call sites. Rust-library functions can also partially
apply `shorten` using named lifetimes:

```ocaml
pub let bind<lifetime 'long: 'short, lifetime 'short>
    (value : &'long I32) : &'short I32 -> &'short I32 =
  shorten value
```

The returned closure captures `value` without copying its referent. Rust
checks the specialized outlives bounds and rejects use of the closure after
the referent expires. For a fully applied named call in an
executable, the compiler specializes the ordinary types but keeps the
declared lifetimes distinct in a native Rust function. This also works for
recursive calls. Named partial applications with concrete callable types
also preserve the bounds. They evaluate supplied arguments once and store
them in the executable's boxed closure; captured borrows and later borrowed
arguments must be valid for the closure's inferred lifetimes. Bounded
executable functions must declare their parameters in the binding. Local
function declarations and trait implementations do not yet support these bounds.

## Callable record fields

Single-stage callable fields have a fixed Rust layout. A reusable `A -> B`
field is `Box<dyn Fn(A) -> B>`; a consuming `FnOnce<A, B>` field
is `Box<dyn FnOnce(A) -> B>`. Both default to a `'static` environment.
Arem record literals and updates box
the callable they assign. `Type::new(...)` takes a boxed callable for each
such field, so a Rust caller can use `Box::new` with its own closure.

```ocaml
pub type Callbacks = { pub repeat: I32 -> I32; pub take: FnOnce<Unit, String> }
pub let make (offset : I32) (text : String) : Callbacks =
  { repeat = fun value -> value + offset; take = fun once _ -> text }
```

```rust
let callbacks = generated::make(1, String::from("owned"));
assert_eq!((callbacks.repeat)(40), 41);
assert_eq!((callbacks.repeat)(41), 42);
assert_eq!((callbacks.take)(()), "owned");
```

Calling a reusable field borrows the callable. Calling a consuming field moves
it out of its record; Rust rejects a second call, and the remaining fields are
still available. Borrowing an input for the duration of a call does not require
that input to be `'static`. `--no-std` uses `alloc` for these fields.

Add `+ 'env` to a callable field to tie its captures to a declared record
lifetime:

```ocaml
pub type Reader<lifetime 'env> = { pub read: Unit -> I32 + 'env }

pub let reader<lifetime 'env> (value : &'env I32) : Reader<'env> =
  { read = fun _ -> *value }
```

The generated field is `Box<dyn Fn(()) -> i32 + 'env>` with the record's
lifetime. `FnOnce<Unit, I32> + 'env` works the same way and is still consuming.
Different fields can name different lifetimes. This annotation constrains the
closure's environment, independently of its call arguments. Rust checks that
the closure does not outlive anything it captures.

## Matching

Library matches reuse the checker's exhaustiveness, usefulness, and visibility
checks. They support records, products, variants, nested recursive patterns, numeric,
String, character, Bool and Unit literals, wildcards, and guards. A scrutinee is
evaluated once; only a selected arm body runs. Source guards run once for the
candidate arm after its pattern tests.

Matching an owned value moves bound payloads. Matching a shared reference binds
shared references. Strings are tested without cloning; failed guards do not
consume their bindings. A generated unreachable fallback bridges the checker's
coverage proof to Rust for literal tests lowered as guards.

## Regular recursive types

```ocaml
pub type Pair<'a, 'b> = { pub left: 'a; pub right: 'b }
pub type Tree<'a> = Leaf of 'a | Branch of Pair<Tree<'a>, Tree<'a>>

pub let rec leaves (tree : &Tree<'a>) : U64 =
  match tree with
  | Leaf _ -> 1u64
  | Branch children -> leaves children.left + leaves children.right
```

Both native backends box each declaration field or constructor payload whose
type contains that declaration's own nominal type. Source construction, updates,
projection, and pattern bindings handle this indirection automatically, with no
implicit sharing or cloning. A callable record field already has an indirect
layout. Rust callers see the
actual Box in recursive public fields/variant payloads; nonopaque record `new`
accepts source-level field values and boxes recursive ones itself.

For example, Rust constructs a branch with
`Tree::Branch(Box::new(Pair::new(left, right)))`, or calls an exported Arem builder.
no_std recursive layouts use alloc and require an allocator in final applications.

Recursive uses must preserve all declared type parameters, in order. Type-changing
recursion such as `Bad<'a> = Next of Bad<Bad<'a>>` is rejected. Mutually recursive
forward declarations are not supported. Nested boxed-edge patterns, including
`Succ (Succ _)` and tuple payloads, work in both backends. Pattern/guard tests
borrow first, and payloads move only into the selected arm. Recursive traversal
and destruction use the native stack; stack-safe
execution and tail-call guarantees are not provided.

## Initial collections

`open Alloc.List` provides `List<'a> = Nil | Cons of 'a * List<'a>`,
plus `empty`, `singleton`, `cons`, `append`, `take`, `drop`, `is_empty`, `length`,
and `reverse`.

```ocaml
open Alloc.List
open Alloc.String (from)

let values : List<String> =
  cons (from "first", singleton (from "second"))
let count = length &values
let reversed = reverse values
```

`cons` takes one owned `(head, tail)` tuple, avoiding a reusable curry stage that
would have to clone its head. `length`/`is_empty` borrow; `reverse` moves elements.
`append (left, right)` consumes both lists, placing the elements of `left`
before those of `right` without cloning.
`take (count, list)` and `drop (count, list)` consume the input list and keep
either its prefix or its remaining suffix, respectively. The count is `U64`.
A count larger than the list length takes the entire list or leaves `Nil`,
respectively.
Lists are linked, not vectors, and their traversal/drop currently use the stack.
The previous Node workaround is removed; see [product types](products.md).

`open Alloc.Vec` provides the native buffer `Vec<'a>`. Besides `empty`,
`singleton`, `from_utf8_text`, and `into_utf8_text`, `to_list` converts an owned
`Vec<'a>` into an owned `List<'a>` and `from_list` converts an owned `List<'a>`
into an owned `Vec<'a>`; both preserve element order and move every element.
These conversions are pure.
`size` returns the element count and the original buffer. `concat (left, right)`
moves both buffers' elements into one, and `split_suffix (buffer, count)` moves
up to `count` trailing elements into a second buffer. Both preserve element
order without cloning and use logarithmic stack depth in the number of
elements moved.

```ocaml
open Alloc.Vec
open Alloc.List
open Alloc.String (from)

let values : List<String> =
  let buffer : Vec<String> = from_list (Alloc.List.singleton (from "first")) in
  to_list buffer
```

`open Alloc.String` also provides `chars`, which decodes an owned `String` into
an owned `List<Char>`, preserving the order of Unicode scalar values.
`String.from` consumes a `List<Char>` to produce an owned UTF-8 `String` in
the same order.

## Examples and limits

- [DataLibrary.arem](../examples/DataLibrary.arem) exports generic pairs and trees.
- [Lists.arem](../examples/Lists.arem) is a runnable hosted list program.
- [RecordLibrary.arem](../examples/RecordLibrary.arem) illustrates record privacy.

```sh
cargo run -p aremc -- --emit-rust --no-std examples/DataLibrary.arem -o target/data_library.rs
rustc --edition=2024 --crate-type=rlib --crate-name=data_library target/data_library.rs
```

Native [Fn/FnOnce callback parameters](library-callables.md) are supported.
Exports can also return [one- or two-stage opaque closures](library-callables.md).
Records can also store [owned deferred IO actions](ffi.md#exporting-a-deferred-action-to-rust).
Callable results beyond two stages, callable variant payloads, fields with elided
borrows, and top-level initialization of other owned layouts remain
unsupported. A callable record field cannot take another callable or return a
borrowed value. Rust checks the storage lifetime; a generic callback parameter
without a matching outlives guarantee cannot be boxed into a callable field.
The checker and executable
backend support a broader subset.
