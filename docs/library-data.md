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

## Callable record fields

Single-stage callable fields have a fixed Rust layout. A reusable `A -> B`
field is `Box<dyn Fn(A) -> B + 'static>`; a consuming `FnOnce<A, B>` field
is `Box<dyn FnOnce(A) -> B + 'static>`. Arem record literals and updates box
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
still available. The stored callable's environment must be `'static` (owned
captures are supported). Borrowing an input for the duration of a call does
not require that input to be `'static`. `--no-std` uses `alloc` for these fields.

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
plus `empty`, `singleton`, `cons`, `is_empty`, `length`, and `reverse`.

```ocaml
open Alloc.List

let values : List<String> =
  cons ("first", singleton "second")
let count = length &values
let reversed = reverse values
```

`cons` takes one owned `(head, tail)` tuple, avoiding a reusable curry stage that
would have to clone its head. `length`/`is_empty` borrow; `reverse` moves elements.
Lists are linked, not vectors, and their traversal/drop currently use the stack.
The previous Node workaround is removed; see [product types](products.md).

## Examples and limits

- [DataLibrary.arem](../examples/DataLibrary.arem) exports generic pairs and trees.
- [Lists.arem](../examples/Lists.arem) is a runnable hosted list program.
- [RecordLibrary.arem](../examples/RecordLibrary.arem) illustrates record privacy.

```sh
cargo run -p aremc -- --emit-rust --no-std examples/DataLibrary.arem -o target/data_library.rs
rustc --edition=2024 --crate-type=rlib --crate-name=data_library target/data_library.rs
```

Native [Fn/FnOnce callback parameters](library-callables.md) are supported.
Exports can also return a single [opaque closure](library-callables.md).
Nested callable results, callable variant payloads, stored borrowed values,
strict top-level value initializers, and IO fields or parameters remain
unsupported. A callable record field cannot take another callable or return a
borrowed value. Rust checks the storage lifetime, including when a generic
callback is offered without a `'static` guarantee. The checker and executable
backend support a broader subset.
