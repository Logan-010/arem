# Ordinary IO, monads, and Rust declarations

`Core.IO` is an ordinary Arem library. It has no private injected compiler names.
The compiler uses its public `defer` and `unsafe_perform_io` functions as the
standard foreign-call construction and executable-entry contracts. These functions
are checked and specialized normally, not replaced by intrinsic implementations.

Portable Core.IO uses core + alloc. Hosted output and Rust IO errors are defined
in `Std.IO`; programs using them open both modules. Prelude's internal Core.IO
import does not re-export its names. See [no_std support](no-std.md) for the
current first-order library backend's portability and ABI limits.

## Types and abstraction

```ocaml
pub opaque type IO<'a> = IO of FnOnce<Unit, 'a>

pub let defer thunk = IO thunk
pub let pure value = IO (fun once _ -> value)

pub let unsafe_perform_io action =
  match action with
  | IO thunk -> thunk ()

pub let bind (action : IO<'a>) : FnOnce<FnOnce<'a, IO<'b>>, IO<'b>> =
  fun once (continuation : FnOnce<'a, IO<'b>>) -> IO (fun once _ ->
    unsafe_perform_io (continuation (unsafe_perform_io action)))
```

The constructor of an opaque type is visible only in its defining module.
Outside code can use the exported type and functions but cannot construct or
match its representation. These rules apply equally to project libraries.
All named declarations are private by default. `pub let`, `pub type`,
`pub trait`, `pub foreign`, and `pub foreign type` explicitly expose APIs.
`pub type` also exports its constructors unless the type is opaque; a private
type exports neither its name nor its constructors. Public signatures, including
inferred signatures, cannot expose private types. Public opaque representations
may use private implementation types because those representations are hidden.
The subset supports generic algebraic types with multiple nullary or
single-payload constructors, including the single-constructor IO wrapper.
Matching supports nested constructors, primitive literals, binding/wildcard
catch-alls, and Bool `when` guards with structural exhaustiveness checks.
Recursive types and alternative patterns remain future work. These Arem
variants lower to their own native Rust enums, not automatically to Rust's
`Option` or `Result`; the foreign `throws` conversion below remains separate.

`IO` is not a builtin type: open `Core.IO` to bring it into scope. Constructing
an action never runs its thunk. Actions are consuming, single-execution values;
repeat effects by constructing fresh actions. `unsafe_perform_io` consumes and executes an action. Its
explicit name acknowledges the purity escape; no extra unsafe block is required.
As with any abstraction implemented using unsafe facilities, its author is
responsible for the purity of exported safe operations. Core has no exemption.

## Monad bind sugar

The standard trait is defined in `Arem/Core/Monad.arem`:

```ocaml
pub trait Monad {
  type Action<'a>;
  let pure : 'a -> Action<'a>;
  let bind : Action<'a> -> FnOnce<FnOnce<'a, Action<'b>>, Action<'b>>
}
```

A library implements the trait directly for its action type:

```ocaml
impl<'a> Monad for IO<'a> {
  type Action<'a> = IO<'a>;
  let pure value = pure value;
  let bind action = fun once (continuation : FnOnce<'a, IO<'b>>) -> bind action continuation
}
```

`let* value = action in body` is dedicated syntax sugar for the selected standard
`Core.Monad.Monad.bind action (fun once value -> body)`. It is **not** an operator
declaration/lookup mechanism. Local functions named `bind` cannot change dispatch;
`let+`, `(let*)` declarations, and other let operators are not supported.

The initial trait subset has one unary generic associated type and static
function methods. Implementations must forward the family parameter unchanged,
supply all methods, and satisfy their generic signatures. Overlapping Monad
implementations for the same trait/type are rejected. The target is the declared
type itself, not a marker or a higher-kinded parameter. Generic implementation
headers are not supported; associated Action must name the target type.
Implementations in reachable modules
participate in type-directed selection, including ordinary project implementations.
In the current sequential checker, declare an implementation before local uses;
dependency implementations are available after their modules are checked.
If neither action nor result determines a unique instance, checking reports
ambiguity; inferred generic Monad constraints are not implemented yet. Native
lowering specializes source method bodies, not a public Rust trait ABI.

## Foreign declarations

```ocaml
open Core.IO
open Std.IO

pub foreign type IoError = rust "std::io::Error"
pub foreign write_file : String -> FnOnce<String, IO<Unit>> =
  rust "std::fs::write" throws IoError
```

Every module can declare foreign functions and opaque foreign types. Paths are
explicit `::`-separated Rust identifiers, not arbitrary expressions or macros.
Calls use native owned values, shared references, and typed callbacks, with no
automatic cloning of foreign handles. `Unit -> IO<T>` denotes a nullary Rust
function; curried arguments map to Rust's positional arguments. Use consuming
partial applications when earlier owned arguments are captured. Numeric widths
map directly to Rust without implicit casts; there is no `Int` alias. Foreign
type names currently name concrete, nongeneric Rust types. Explicit lifetimes,
mutable references, Rust unsafe-function declarations, and generic foreign data
layouts are not implemented.

Ordinary foreign functions must return the standard `IO<T>` type; explicit
[pure trait bridges](traits.md#pure-rust-trait-bridges) are separate. Applying
a foreign function constructs a deferred action through the library's `defer`;
it never invokes Rust immediately. `throws ErrorType` declares a Rust
`Result<T, ErrorType>` return, exposing `IO<T>` and converting `Err` to a typed
exception. Without `throws`, no Result conversion is implied. The underlying
error type must implement Rust `Display` and be `'static`; its actual payload is
retained as an owned value, not cloned or reduced to a message.

Signatures are explicit interoperability contracts: Arem checks their source
types/effect boundary; compiling emitted Rust validates the Rust arguments,
return/error types, and required bounds. Host builds must provide Cargo
dependencies or `rustc --extern` linkage. The compiler does not inspect crates or
resolve dependencies automatically. Typed callbacks use the generated runtime's
fallible callback ABI, not an assumed plain Rust `Fn(A) -> B` ABI.

The separate Rust-library backend now exposes pure [native Fn/FnOnce callback
parameters](library-callables.md). Those infallible contracts are not implicit
adapters to this foreign/runtime ABI; IO/error transport remains separate work.

The emitted general Rust support module exposes output and typed exception
transport helpers. Core uses these through the same foreign declarations as any
project library; there is no module-name-based permission check or private IO
primitive injection.

## Typed recovery

```ocaml
let main : IO<Unit> =
  catch (write_file "." "not directory contents")
    (fun (error : IoError) -> print_line "Recovered from a file-write error")
```

`catch : IO<'a> -> FnOnce<('error -> IO<'a>), IO<'a>>` is an ordinary library function.
The handler's parameter type, inferred from annotations or usage, selects the
exact Rust exception payload type. An unconstrained type cannot be lowered and
needs an annotation. Nonmatching errors propagate to an outer handler. Errors
raised by a handler likewise propagate outward rather than re-entering that
same handler. Successful actions never invoke their handlers. Recovery and
effects remain deferred; constructing a caught action does not execute it early.

The native runtime uses an explicit typed error channel, not Rust panic unwinding.
Rust panics, including integer arithmetic panics when overflow checks are enabled
and integer division traps in either configuration, are not catchable IO exceptions.
Unhandled IO exceptions produce a diagnostic and nonzero exit status. There is
no blanket panic-to-exception conversion or stack-safety guarantee for deep binds.
