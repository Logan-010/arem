# Immutable nominal records

```ocaml
pub type Record<'a> = { name: String; pub data: 'a };

let original : Record<I32> = { name = "initial"; data = 41 }
let updated = { original with name = "answer"; data = 42 }
let answer = updated.data
```

Record declarations use `type`, not a separate `struct` keyword. Fields have
explicit types, may mention declared generic parameters, and are immutable.
Both `;` and `,` separate fields; trailing field separators and an optional `;`
after a record **type declaration** are accepted. Record expressions and patterns
use explicit `field = value` entries. A field name without an `= value` is
**field punning**: it names a field whose value is the same-named value in
scope, so `{ name, x = 2 }` is desugared to `{ name = name; x = 2 }`. Punning
may appear in literals and in updates (`{ base with data }`), may be mixed with
explicit entries in any order, and still requires the record type to be selected
by an annotation or context.

Records are nominal: two declarations with identical fields are distinct types.
A literal's surrounding type annotation or function argument type selects its
record type. Without context, the checker selects an in-scope record only when
its supplied field names identify a unique declaration. Otherwise, add a type
annotation; there is no structural/row-polymorphic record inference. Construction
requires every declared field exactly once; missing, unknown, and duplicate
fields are errors. Empty records are supported, using context when necessary.

## Visibility is separate from construction

- A record's type name is private unless declared `pub type`.
- Every field is private unless individually marked `pub`.
- Within the defining module, all fields may be accessed and destructured.
- Outside that module, only `pub` fields may be accessed or named in patterns,
  even when a private field's subpattern is `_`.
- A nonopaque record whose type is in scope may be constructed with **all** its
  fields, including private fields. Updates likewise may replace private fields.
- `opaque` prevents external construction and updates, but does **not** prevent
  access to or destructuring of individually public fields.

For example, another module may construct `Record` and read `data`, but may not
read or destructure `name`. It may replace `name` using an update. In contrast:

```ocaml
pub opaque type Handle = { hidden: String; pub age: U8 }
pub let create _ : Handle = { hidden = "internal"; age = 7u8 }
```

Callers may use `(create ()).age` or match its `age`, but cannot construct or
update a `Handle` directly. `open Library (Handle)` imports the type; record
fields are not standalone value exports or algebraic constructors.

### Private named field types

Public records may contain module-private named types, in private **or** public
fields. Exporting the record does not export those type names or constructors.
Clients can nevertheless pass values of inferred private types:

```ocaml
-- Library.arem
type Secret = Secret of String
pub opaque type Seed = { pub token: Secret }
pub type Packet = { secret: Secret; pub age: U8 }
pub let seed _ : Seed = { token = Secret "internal" }
```

```ocaml
-- Client.arem
open Library
let seed = seed ()
let packet : Packet = { secret = seed.token; age = 7u8 }
```

The client cannot name `Secret`, construct its variant, or read `packet.secret`.
Its inferred `seed.token` value is sufficient for construction. Ordinary public
binding signatures still cannot directly expose private types; this exception
is specifically for record field declarations.

## Ownership, updates, and evaluation

Accessing an owned record's field uses Rust's native move/Copy behavior: String,
IO actions, and other non-Copy payloads move; primitives may copy. A shared record
reference yields a **shared reference to the field**, not a hidden clone:

```ocaml
let view = &record
let borrowed_data = view.data
```

Direct calls to reusable (`->`) function fields borrow the callable, so repeated
calls are allowed. Calls to `FnOnce` fields consume them. Extracting an owned
function field as a value still follows ordinary moves.

Use explicit cloning when needed. Records receive no automatic `Clone` or `Copy`
implementations, even when all their fields are primitive. Borrowing, partial
moves, escaping references, and repeated consuming calls remain rustc's checks;
`aremc --check` checks front-end types and visibility, not ownership.

`{ base with field = expression }` consumes its owned base record, including when
every field is replaced. Shared references cannot be update bases. Updates retain
the same nominal type and generic arguments; type-changing updates are not
implemented. Unspecified fields move from the base, and overwritten fields are
discarded normally. No old field is silently cloned.

Construction evaluates supplied expressions once, in their written order, not
declaration order. Updates first evaluate the base once, then supplied replacement
expressions in written order. IO fields remain deferred actions, not implicit
effects. These rules do not make fields mutable or add assignment syntax.

## Destructuring and coverage

```ocaml
let describe (record : Record<Bool>) =
  match record with
  | { data = true } -> "yes"
  | { data = false } -> "no"
```

Omitted fields are implicit wildcards; `{}` matches any value of the selected
record type. Patterns may nest records, variants, and primitive literals, and may
have ordinary `when` guards. Bindings must be unique throughout the whole pattern.
Matching an owned record moves bound payloads; matching a shared record binds
shared field references. A scrutinee is evaluated once, and only the selected
arm runs. Exhaustiveness preserves correlations between **all** fields: patterns
for only `(true, true)` and `(false, false)` do not cover a two-Bool record.
Guarded arms do not establish coverage; unreachable arms are diagnosed.

## Native lowering and current limits

The executable backend (`--emit-rust-bin`) emits native typed Rust structs with
internal names and named fields. It does not use an erased record map or boxed
value interpreter. Generic functions specialize as before, including record
fields containing callables and actions. See [the runnable example](../examples/Records.arem).
Named lifetimes on borrowed records are preserved in the generated Rust
layout; rustc checks that a borrow does not escape its owner.

The library backend (`--emit-rust`, optionally `--no-std`) supports generic records,
construction, field projection, consuming updates, and record-pattern matching.
See [the Rust record API](#rust-library-api) below and
[generic/recursive library data](library-data.md). Library fields support
[single-stage callables](library-data.md#callable-record-fields) and
[explicitly named borrows](library-data.md#borrowed-record-fields).

Direct regular recursive fields use automatic boxing in both backends. Mutual or
type-changing recursion, field punning, mutable fields, automatic trait derivation,
and a stable binary/layout ABI are not implemented. Unconstrained polymorphic
**value** initializers still need concrete annotations.

## Rust-library API

```sh
cargo run -p aremc -- --emit-rust --no-std examples/RecordLibrary.arem -o target/record_library.rs
rustc --edition=2024 --crate-type=rlib --crate-name=record_library target/record_library.rs -o target/librecord_library.rlib
```

Public record declarations in the entry module are exported under their Arem
names, alongside the module's public functions. Nonopaque records provide
`Type::new(...)`, taking **all** fields in declaration order, including private
fields. Only individually `pub` fields are public to external Rust callers.
Opaque records have no public constructor; create them through exported Arem
functions. A hidden internal field prevents external struct literals, even for
empty records or opaque records whose named fields are all public.

```rust
let point = record_library::Point::new(1, 2);
assert_eq!(*record_library::x(&point), 1);
let updated = record_library::with_x(point, 42);
assert_eq!(updated.x, 42);
```

Records have distinct nominal Rust types, even when fields match. Dependency
records needed by live functions or fields are emitted transitively; dependency
type names are not automatically re-exported at the crate root. Private named
record fields may still be passed around through inferred Rust types without
exporting their names. Public entry records are roots even if no function uses
them; dead private/dependency layouts do not introduce allocation requirements.

There is no implicit Clone/Copy implementation. Owned projections move non-Copy
fields, shared projections return shared references, and updates consume the
base even when replacing every field. Field expressions evaluate once in written
order, after the update base. rustc remains responsible for ownership/lifetimes.
Raw identifiers accommodate Rust keywords in supported Arem names.

This is a Rust source API, not `repr(C)`, a stable layout/ABI promise, or a
Rust-side enforcement of functional purity. Rust callers can mutate public fields
on mutable Rust values. no_std records use core and, when live field layouts
contain String, alloc. See [no_std support](no-std.md).
Generic parameters become ordinary Rust type parameters, with PhantomData for
unused parameters. Recursive public fields expose Box in Rust; `new(...)` accepts
the source-level value and boxes recursive edges internally.
