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
use explicit `field = value` entries; field punning is not implemented.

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

Recursive record types, field punning, mutable fields, automatic trait derivation,
and a stable public Rust record ABI are not implemented. Like other source-defined
types, record declarations require executable emission; the existing first-order
`--emit-rust` library backend diagnoses them rather than silently dropping them.
Unconstrained polymorphic **value** initializers still need concrete annotations.
