# Arem language design

This document separates approved requirements from open decisions. Examples are
design sketches, not a claim that the compiler can compile them yet.

## Approved requirements

### Syntax and types

- Follow OCaml syntax closely, including positional, curried function arguments.
- Do not support optional or labelled arguments.
- Infer types by default; allow explicit type annotations.
- Evaluate strictly, not lazily. Evaluate function/argument expressions left to
  right and top-level initializers in source order within each module.
- Use Rust-style naming: snake_case for value/function names, including
  `unsafe_perform_io`. The approved entry-point annotation is `IO<Unit>`;
  type applications therefore use angle brackets rather than OCaml's postfix
  type-constructor syntax.
- Keep ordinary language constructs purely functional. OCaml syntax does not
  imply support for OCaml's unrestricted mutation or effects.

For example, the intended binding and annotation syntax is:

```ocaml
let add x y = x + y
let main : IO<Unit> = program
```

Here `program` stands for an action defined elsewhere, not a builtin.
The checker subset is described below. The former provisional `Int` builtin has
been removed in favor of the concrete numeric types below.

### Numeric types and literals

- The numeric types are `U64`, `U32`, `U16`, `U8`,
  `I64`, `I32`, `I16`, `I8`, `F64`, and `F32`. These map to Rust's corresponding
  `u64`, `u32`, `u16`, `u8`, `i64`, `i32`, `i16`, `i8`, `f64`, and `f32` types.
- Use lowercase Rust-style literal suffixes to select a concrete numeric type:
  `1u64`, `1u32`, `1u16`, `1u8`, `1i64`, `1i32`, `1i16`, `1i8`, `1.0f64`,
  and `1.0f32`. The PascalCase names are types, not literal suffixes.
- The long-term goal is to make standard-library math functions generic using Rust traits and appropriate
  trait bounds, interoperating with native Rust generics rather than hard-coding
  the API to one integer type. Each operation should require the capabilities it
  needs; this does not require every function to accept every numeric type.

For example:

```ocaml
let count : U64 = 1u64
let offset : I32 = 1i32
let ratio : F64 = 1.0f64
let fraction : F32 = 1.0f32
```

These types/literals work in checking and both Rust backends. Unsuffixed integer
and float literals infer their type from context, including annotations and later
uses within the same module; unresolved numeric types default to `I32` and `F64`
at the end of module checking. Literal values must fit the inferred type; there
is no automatic widening to accommodate a large value. Integer syntax does not
implicitly become floating-point: write `1.0`, not `1`, for an unsuffixed float.
Explicit float suffixes also allow `1f32`/`1f64`.

Decimal floating literals require digits around the decimal point (`1.0`), or
an exponent (`1e3`, `1.5e-2f32`). Underscore separators are accepted. Numeric bases
other than decimal remain deferred. Negative signed minima, such as `-128i8` and
`-9223372036854775808i64`, are accepted; unsigned negation is rejected.

Operators require operands of the same concrete numeric type; no implicit
cross-type promotion or conversion is performed. Integer arithmetic follows the
Rust compilation's overflow-check configuration: addition, subtraction,
multiplication, and negation panic on overflow with checks enabled and wrap with
checks disabled. Integer division by zero and signed minimum divided by minus one
panic in either configuration. For direct rustc builds, use `-C overflow-checks=on`
or `-C overflow-checks=off`; optimization level alone does not define this policy.
Use consistent overflow settings for generated libraries and their Rust consumers;
mixed-profile cross-crate optimization follows rustc's behavior, not an Arem-specific guarantee.
Arithmetic is evaluated at runtime, including literal-only expressions and strict
initializers; out-of-range literals are still compile-time errors. Both backends
emit native Rust arithmetic trait calls, avoiding rustc constant-arithmetic lint
failures without disabling lints. Floating arithmetic uses native Rust IEEE behavior, including
infinity/NaN from arithmetic and partial comparisons. Non-finite **literal**
values are diagnosed as out of range. There is no assumed total float ordering.

Operator functions can infer generic trait bounds; unconstrained numeric literals
still default to `I32` or `F64`. Use
[`Core.Num.Convert`](numeric-traits.md#explicit-conversions) for explicit
lossless and checked conversions. `Int` is not a compatibility alias.
See [the numeric roadmap](roadmap.md#fixed-width-numbers-and-trait-generic-math).

### Effects

- `IO` is a monad representing effects; constructing an action must not execute it.
- The program's `main` is the sole safe entry point for evaluating `IO`. Library
  functions can construct, return, and compose actions, but cannot safely run them
  to obtain pure results. The generated runtime executes the entry-point action.
- The entry point is an action binding, `let main : IO<Unit> = ...`, not a
  function taking a unit argument. Strict evaluation can build and compose this
  action, but must not execute its effects until the runtime evaluates it.
- Support mutable cells in `IO`, including `IOVar` and `MVar`-style facilities.
  Their operations remain effectful even though their handles can be passed around.
- Provide the explicitly unsafe escape hatch `unsafe_perform_io`, analogous to
  Haskell's `unsafePerformIO`, for foreign functions that are pure or observably
  pure. This is an exception to the safe evaluation
  rule, not a way for the compiler to prove a foreign call pure.
- The programmer using that escape hatch is responsible for preserving purity;
  observable mutation, nondeterminism, and evaluation-order-dependent behavior
  cannot be made pure merely by wrapping them.

#### First executable milestone

IO is defined in ordinary Arem source as an opaque wrapper over a thunk. Core
has no exclusive compiler privileges. The original private IO primitive injection
has been removed. See [the type, foreign, and recovery subset](ffi.md).

- IO actions are consuming: execute each action once, and construct fresh actions
  to repeat effects. Construction never executes effects. Values use native Rust
  ownership and references, not automatic sharing or cloning.
- `Core.IO` supplies ordinary `defer`, `pure`, `bind`, and
  `unsafe_perform_io : IO<'a> -> 'a`. The explicit runner name is sufficient to
  acknowledge unsafe execution; no extra block is required.
- Hosted `print_line` and `IoError` live in `Std.IO`, imported explicitly.
  Core uses Rust core only, Alloc may also use alloc, and Std is hosted; see
  [no_std library emission](no-std.md).
- `let* value = action in body` is dedicated sugar for the standard
  `Core.Monad.Monad.bind` method selected by the action family. It is not an
  extensible operator or lexical `bind` lookup. Ordinary source traits and
  implementations supply a generic associated `Action<'a>` type and generic
  bind. An [explicit `Monad` bound](library-traits.md#generic-associated-types-and-monad)
  also allows generic `let*`; the input and continuation result must use the
  same action family. Without an explicit generic header, `let*` can infer the
  bound from an input typed as `Monad.Action<'m, 'a>`.
- `Core.IO` bind defers both the first action and its continuation. `Core.Option`
  bind calls the continuation only for `Some`; `Core.Result` bind only for `Ok`.
  A `Result` chain can change its success type but must keep its error type.
- `let* _ = action in body` discards the action's result regardless of its type.
  `let* () = action in body` destructures the result and requires it to be `Unit`.
- `let**`, `let***`, and longer forms bind one nested layer per star. The
  supported stacks have zero or more leading `IO` layers followed by `Result`
  and `Option` layers. Leading `IO` layers run in order in one deferred action.
  Each `Err` or `None` skips the continuation and is returned at its original
  short-circuit layer. See [nested monad sequencing](ffi.md#nested-monad-sequencing).
- Fallible foreign calls return `IO<Result<T, E>>`. `Core.Result.Result` maps
  directly to Rust's Result; errors are returned and handled explicitly.
  Rust/integer panics retain Rust behavior.
- Use `aremc --emit-rust-bin` for self-contained executable Rust source, compiled
  with `rustc`. Preserve existing `--emit-rust` library behavior. Automated
  build/run remains future `aremgo` work.

Ordinary closures and actions can have thread-local data or borrowed captures.
Hosted [concurrency](../Arem/Std/README.md#concurrency) accepts a consuming lambda
of type `Worker<T>` at `Std.Async.forkIO` and `Std.Concurrent.forkOS`. It
constructs and executes its `IO<T>` body on the worker. Rust checks that its
captures and the returned value are `Send + 'static`. `Std.Async.forkAsync`
spawns a sendable Rust future on the Tokio executor, while `Std.Async.block_on`
drives a future directly. `Future<T, Op>` keeps the concrete operation inline,
without boxing it. Async file, HTTP, and timer operations return futures
without starting their work. Hosted cells, synchronous channels, and semaphores
expose mutation and blocking operations through `IO`.

`let async name parameters = body` defines a function that returns an unstarted
future; with no parameters it binds an unstarted future value. An annotation
on the async declaration describes the body's result. `async (body)` builds
a future inline, moving captured values into it. `await (expression)` is
allowed inside an async body. It waits for a `Future<T, Op>` and evaluates to
`T`. If the operand is `IO<Future<T, Op>>`, the async body runs that action
first to construct the future. A fully applied `foreign async` call may
also be awaited directly. Ordinary nested function bodies and deferred
`let*` continuations do not inherit the surrounding async context. Rust
validates that generated async operations are `Send`. Rust-library emission
currently requires owned captures. Its generated operations can be generic
over sendable type parameters.

Dependency modules initialize once before their importers, visiting imports in
source order; each module's strict initializers run in source order, including
unused initializers. IO effects remain deferred until main executes, unless the
programmer explicitly uses the unsafe runner.

### Rust interoperability

The intended import form is:

```ocaml
open rust Rayon.Prelude
```

- Arem can bridge to Rust code and Cargo dependencies.
- Ordinary foreign calls go through `IO`, even when the imported Rust function
  appears pure. The explicit unsafe escape hatch is the opt-out.
- Opening a Rust prelude must eventually support importing traits, not just
  free functions; Rayon relies on traits for its extension methods.
- Foreign signatures, crate/path casing, Rust type mappings, lifetimes,
  ownership, trait resolution, and manifest dependencies still need design work.
- No automatic conversion of a Rust call into a trusted pure Arem call.

### Rust macro invocation

Use `foreign macro` to name a Rust macro. Mark it `foreign pure macro` only
when its expansion is pure:

```ocaml
foreign macro println = rust "std::println"
foreign pure macro format = rust "std::format"

let main =
  let banner = (format "Answer: {}" 42 : String) in
  (println "{}" banner : Unit)
```

- The Rust path is a `::`-separated identifier path. It can name a declarative
  macro or a function-like procedural macro from any Rust dependency declared
  in `[cargo.dependencies]`. Use the Cargo dependency alias in the path. The
  Arem compiler checks its syntax; Rust resolves and expands the macro.
- Macros are module-local: they cannot be `pub`, cannot be re-exported, and
  cannot be passed around as values — only annotated invocations are allowed.
- Every invocation must carry an explicit type annotation on the application,
  `(println "Hello" : Unit)`; zero-argument invocations annotate the bare
  name. The annotation describes the Rust expansion's result. An unqualified
  macro returns `IO` of that result. The expanded code runs only when the
  action is performed. For example, `(println "Hello" : Unit)` has type `IO<Unit>`.
  A `pure` macro returns the annotated type directly; annotating a pure
  expansion as `Core.IO.IO` is rejected.
- String literal arguments are passed as Rust string literal tokens. This lets
  macros such as `println!` and `format!` use them as format strings. A variable
  containing a `Str` is still a runtime value.
- Other arguments are strict expressions, evaluated exactly once in source
  order and passed as generated bindings. A macro that repeats an argument
  cannot re-evaluate its expression. These arguments are evaluated when the
  invocation is evaluated, before a deferred action is performed.

### Unsafe expressions

Use `unsafe (expression)` around an invocation whose Rust macro expansion
requires unsafe operations, for example `unsafe (macro_name arguments : ResultType)`.
Arem cannot inspect the expansion; Rust checks it in the generated code.

The block preserves the expression's type and evaluation behavior. In
particular, wrapping an `IO<T>` action in `unsafe (...)` still returns a
deferred `IO<T>`. The scope is lexical: wrapping a call does not authorize
unsafe operations in the called function's definition.

### Rust derives and attributes

Put `#[derive(...)]` before a source-defined record or variant type to apply
Rust derives to its generated type. The arguments are quoted Rust paths.
`#[rust("path")]` and `#[rust("path", "arguments")]` emit Rust attributes,
including procedural attribute macros and derive helper attributes. The
optional second string contains the balanced Rust tokens inside the attribute's
parentheses. Helper attributes can also precede a record field or variant.

```ocaml
#[derive("serde::Serialize", "serde::Deserialize")]
pub type Packet = {
  #[rust("serde", "rename = \"id\"")]
  pub packet_id : I32
}
```

`aremgo` supplies Serde and its derive feature when a program imports `Std`
or one of its child modules. Use the [typed Std codecs](../Arem/Std/README.md#typed-serialization)
with the derived types. The supported Serde derives omit compiler-generated
marker fields and variants; the encoding still follows the chosen format and
Serde attributes. Other Rust macros see the generated Rust layout.
Rust validates methodless Rust trait bounds against the generated type.
For Rust trait-method dispatch, declare `foreign impl` evidence as usual.
Attributes do not apply to Arem bindings or `foreign type` aliases.

See the runnable [Rust macro](../examples/rust-macros) and
[Serde derive](../examples/serde-derive) projects.

### Unit tests

```ocaml
foreign pure macro assert_eq = rust "core::assert_eq"

let double n = n + n
test doubles_an_integer = (assert_eq (double 21) 42 : Unit)
```

`test name = expression` is a module-level declaration. Its body can use
earlier bindings and imports in scope, including private helpers. Test names
must be Rust-compatible and unique within their module; they are not Arem
values or exports. The body must return `Unit` or `IO<Unit>`. For `IO<Unit>`,
the test harness runs the action; a panic fails the test.
Start a test declaration on a new line or separate it with `;;`. Elsewhere,
`test` remains available as a value name.

The compiler checks test bodies and emits a separate `#[cfg(test)] mod tests`
with `#[test]` functions for each reachable Arem module that declares tests.
Each test initializes its dependencies and preceding module bindings anew. The
tests are excluded from ordinary Rust builds. Run them with `aremgo test` (no
`let main` required), or compile emitted Rust with `rustc --edition=2024 --test`.
Tests use Rust's hosted test harness, including when the library itself is
emitted with `--no-std`.

With `aremgo test`, each direct `tests/*.arem` file is built as a separate
integration test target. Its `test name = expression` declarations become
top-level Rust `#[test]` functions. Imported modules expose their ordinary public
bindings but don't contribute tests to that target. Integration test imports
use the project's dependency aliases and look for local modules in `tests/`
before `src/`; ordinary source modules continue to resolve imports from `src/`.

### Standard library

- `Core` is Arem's standard library, with PascalCase module names, Rust-inspired
  organization, and a planned trait-centric API. It is not the Rust `core` crate, nor a promise of
  Rust API parity or Rust's allocation-free `no_std` boundary.
- Keep native traits, primitive operations, optional/error types, iteration,
  formatting, and the effect/concurrency facilities in the standard-library plan.
  Language/compiler support must precede exposing their APIs.

The initial `Core/` sources provide pure `Core.Bool`, `Core.Cmp`, and `Core.Num`
functions, plus forwarding bindings in `Core.Prelude`. The Prelude is opened
implicitly at the beginning of every module. A leading whole-module
`unopen Core.Prelude` disables loading that default import (comments are allowed).
Selective `unopen Core.Prelude (abs)` instead hides only `abs`; later whole-module
unopens remove the currently imported names without unloading the module.
These directives do not change dependencies' own defaults. An explicit later
`open Core.Prelude` can restore its names. Implicit opens are ordinary imports:
they are cached, not re-exported, and can be shadowed by later bindings/opens.
Core's bootstrap sources opt out explicitly to avoid cycles; there is no special
Core exemption. `open Core` itself still loads an empty root module, and other
child modules require explicit opens.
The Prelude internally opens portable `Core.IO`, but does not re-export its
names. Open `Core.IO` for IO types/combinators and `Std.IO` for hosted output.
Builtin types remain compiler-known independently of value imports, with their
arities/native mappings in the shared standard-library type catalog.

Bundle registered `.arem` sources into the compiler. The reserved PascalCase
`Core` and `Std` prefixes resolve only through this registry, independently of project roots
and the compiler executable's location. Unknown modules are errors; local files
must not replace standard modules. Bundled modules use virtual source IDs such
as `Core/Cmp.arem` and carry source text for diagnostics. Core sources pass
through the normal parser and type checker. Pure helpers lower through the
ordinary backend. IO uses ordinary opaque types, matching, foreign declarations,
and source-defined Monad implementations, available equally to project libraries.
Rebuild the tools after changing bundled sources.

Core.Cmp and Prelude [min/max helpers](comparison.md) are Ord-generic, with
consuming second stages and Rust's tie selection (left for min, right for max).
Core.Num abs/signum use [Signed](numeric-traits.md#signed-magnitude-and-sign).
The absolute value of a signed minimum panics with Rust overflow checks enabled
and wraps to i32::MIN with checks disabled. Boolean helper calls evaluate both arguments strictly; only the
language's `&&` and `||` operators short-circuit argument expressions.

`aremdoc --core Core.Cmp` generates documentation directly from the bundled source.
It remains single-module syntax documentation, not a project-wide standard-library
reference with type/trait resolution. See `Core/README.md` for the current API
and planned scope.

Lowercase Arem `core` paths are not compatibility aliases; they are ordinary
project paths. Rust's external crate name `core` is not renamed. Value/function
names remain snake_case; the documentation flag remains `--core`.

### Comments and documentation

- `--` starts a line comment, ending at a newline or end of file.
- `(* ... *)` is a block comment and can nest, following OCaml.
- Comment markers in string literals are ordinary text. Line-comment markers
  inside block comments do not terminate or change the block comment.
- `--` takes priority over operators, including when adjacent to another
  operator. Write `x - -1`, not `x--1`, for subtraction of a negative value.
- Preserve comments and their byte spans separately from parser tokens so the
  formatter and documentation generator can share compiler infrastructure.
- `aremdoc` is a required standalone app, analogous to Rustdoc.

The initial documentation convention is OCaml-style `(** ... *)` comments.
Leading standalone documentation comments attach to the following top-level
binding; ordinary comments may intervene. Documentation inside a binding,
trailing on a code line, or separated from a binding by an import or `;;` does
not attach to that binding. Decorative `(*** ... *)` blocks remain ordinary
comments. This convention can be extended when module/type/trait syntax lands.

`aremdoc` renders one parsed module as static HTML with declaration navigation,
explicit signatures, Markdown comments, and local documentation links.
Its default syntax-only mode does not resolve imports or validate types;
`--infer` also uses the front-end checker. See [API documentation](documentation.md).

### Traits (core requirement)

- Native Rust-style traits are a main component of Arem, not an optional foreign
  import feature. Arem must eventually support declaring traits, implementing
  them for types, and using trait-constrained functions.
- Keep native traits and imported Rust traits in the compiler design; do not
  replace this requirement with OCaml functors or a foreign-functions-only bridge.
- The initial Monad subset supports one unary generic associated action type,
  static method signatures, direct type implementations, and type-directed bind
  sugar; see [the supported source syntax](ffi.md#monad-bind-sugar).
- Implement Monad directly for its declared action type: `impl<'a> Monad for IO<'a>`.
  There is no separate marker type. Header parameters must be declared and forwarded
  unchanged to the target; specialized implementations are not supported yet.
  `Action<'b>` replaces one parameter of the target type and carries the rest
  through unchanged. For example, `impl<'a, 'e> Monad for Result<'a, 'e>`
  declares `type Action<'b> = Result<'b, 'e>`.
- Ordinary static declarations and concrete dispatch extend this initial subset
  as described below. Ordinary generic bounds and associated projections are
  checked; broader coherence and Rust trait
  compatibility remain staged work. Ordinary static traits now have public
  [Rust source APIs](library-traits.md), including generic associated types
  and the concrete Monad action families used by library `let*`.

[Ordinary static traits](traits.md) now support `Self`, zero or more associated
types, checked concrete implementations, and trait-qualified calls in typed
executables. Implementations require the trait in scope but need not be local
to either the trait or target type; duplicate instances across loaded modules
are rejected. The checker infers ordinary trait predicates through lets and
imports, checks complete explicit bounds universally, and supports qualified
associated projections such as `Combine.Output<'a>` (Self is the first argument).
Generic trait-method executable specialization and ordinary static Rust-library
trait lowering are implemented; see [checker semantics and limits](traits.md#generic-bounds-and-associated-projections-checker).

The next numeric-trait milestone has an [approved staged direction](numeric-traits.md):
inline binding bounds, inferred constraints, Core bridges to Rust arithmetic
traits, Rust-profile integer overflow, and explicit numeric capabilities.
Binding headers such as `let helper<'a: Trait> ...` are checked against their
complete declared bounds. Rust-profile integer
arithmetic, operator predicate inference, and initial source-defined Rust trait
bridges are implemented; see [operator contracts](operators.md).

### Modules

- One module per `.arem` source file.
- `open Module` loads `Module.arem`.
- `open Module.Sub` loads `Module/Sub.arem`.
- Use Rust-compatible module organization and lower to Rust modules.
- Distinguish `open rust ...` from an Arem source-module import.

The explicit source paths above are authoritative: do not silently lowercase
them or substitute Rust's `mod.rs` lookup rules. Naming conversion for emitted
Rust and cyclic-module support still need design work.

The initial file loader uses the following bootstrap policies:

- The source root defaults to the canonical entry file's directory.
  `--source-root DIR` overrides it. Project imports, including those in dependencies,
  resolve from this fixed root, not relative to each importing file.
- The reserved `Core` namespace instead resolves to bundled standard-library
  sources and is independent of this filesystem root.
- Opening a child loads the exact child file; no parent `.arem` file is required
  or implicitly loaded. Only reachable modules are read.
- Check dependencies before their importers, caching each canonical source file
  once. Reject import cycles with a source-located dependency-chain diagnostic.
- Imported project symlinks must resolve inside the source root. An explicit entry file
  may be outside an explicitly chosen root; that root controls its imports.
- Only declarations marked `pub` are accessible outside their defining module:
  `pub let`, `pub type`, `pub opaque type`, `pub trait`, `pub foreign`, and
  `pub foreign type`. A public nonopaque type exports its constructor; opaque
  constructors always remain private.
- `open Module.Sub` makes that module's exported values available both as
  unqualified names and as `Module.Sub.value`. Names become available at the
  `open` declaration, not before it.
- Select unqualified imports with a nonempty comma-separated list:
  `open Core.IO (IO, pure)` imports the `IO` type and `pure` value. A bare type
  selector imports only the type, never its constructor. For a public wrapper
  `Box`, `open Library (Box (Box))` imports only its constructor, and
  `open Library (Box, Box (Box))` imports both. Traits can also be selected by name.
  Constructor lists are checked against the named type and cannot expose private
  or opaque constructors. Unknown/private selections are errors.
- `unopen` accepts the same selectors: `unopen Library (Box)` hides only the
  imported type, while `unopen Library (Box (Box))` hides only its constructor.
  Without a list it hides all current imports from that module. Except for the
  leading Prelude opt-out, the module must already have been opened. Directives
  affect only subsequent declarations, not earlier definition-site scopes.
  They preserve local declarations and names most recently imported from a
  different module, and do not restore previously shadowed imports. Reopening
  can restore names explicitly.
- Every open, including a selective one, enables qualified access to all public
  exports. Unopen affects only unqualified names and retains that qualified access.
  It neither removes dependencies nor suppresses strict module initialization.
- The selector grammar also accepts `Result (Ok, Err)`, selecting constructors
  without the `Result` type; selecting both is `(Result, Result (Ok, Err))`.
  This works for both wrappers and multi-constructor ADTs, including `Core.Result`.
- Export a module's own public declarations, using the last own definition of
  each value name. A later private definition revokes an earlier public export
  of that name. Merely opening a dependency (including the default Prelude) does
  not re-export its declarations.
- Reject public interfaces that mention private types, including inferred
  function signatures, public constructor payloads, trait methods, and foreign
  return/error types. Public opaque types may hide private representation types.
- Later opens and local bindings shadow earlier unqualified names. Qualified
  names retain their module association. An `open` can shadow a module's own
  name for subsequent expressions without changing that module's own exports.
- Validate only the entry source's own `main` as the program entry point; a
  dependency's ordinary function named `main` is not a program entry point.
  Executable main does not need to be public.

Type/trait exports follow the same own-declaration/non-re-export policy, with
opaque constructor privacy. The `public open` extension below adds selected
dependency names to a module's own surface; other visibility forms remain open.

### Re-exports: public open extension

Re-exports extend the existing `open` mechanism with a `public` marker,
reusing its module paths and named/constructor selectors:

```ocaml
open public Core.Num (add, sub)   (* selective re-export *)
open public Core.Bool             (* whole-module re-export *)
```

The selected names — values, types, and constructors, the same selector set as
selective imports — become part of this module's public surface for downstream
importers, so imports resolve transitively through any chain of facades. Inside
the defining file they behave as ordinary opens and follow the existing
shadowing rules: a later public binding replaces the re-export, and a later
private binding revokes it. `unopen` only hides names locally and leaves the
re-export surface untouched. Traits never join a re-export surface: an explicit
selector naming a trait is a diagnostic, and a whole-module re-export simply
leaves traits behind. All import cycles remain forbidden under the current
resolver diagnostics. Re-exports are Arem-level only: the public Rust-library
export roots remain each module's own declarations, so an entry module's
`open public` never widens the emitted Rust API.
The compiler's in-memory `check(source)` helper uses the same implicit Prelude
and bundled Core imports, but never resolves project imports on the filesystem;
use `project::check_file` for filesystem module graphs.

## Product types

Product types use `A * B * C`, with parenthesized tuple expressions and patterns
`(a, b, c)`. Products bind more tightly than arrows and preserve structural arity
and nesting. Shared tuple patterns borrow elements; owned ones move them. Both
native backends support them, including nested patterns across recursive boxes.
`Alloc.List` uses `Nil | Cons of 'a * List<'a>`. See [product types](products.md).

## Records

Generic immutable records use `type Record<'a> = { name: String; pub data: 'a };`,
OCaml-style literals `{ name = "sample"; data = 42 }`, field access `record.data`,
consuming updates `{ record with data = 43 }`, and record match patterns.
Fields are private by default, independently of construction permissions:
nonopaque records allow construction and updates with private fields; opaque
records prohibit external construction/updates but still expose `pub` fields.
Public records may carry private named types without exporting their names.
See [record semantics and examples](records.md) for inference, borrowing, privacy,
exhaustiveness, and executable-backend limits.

## Algebraic types and matching

Declare generic variants using `|`, with an optional leading `|`:

```ocaml
pub type Option<'a> = None | Some of 'a
pub type Result<'a, 'e> = Ok of 'a | Err of 'e

let unwrap_or result fallback =
  match result with
  | Ok value -> value
  | Err _ -> fallback
```

Each constructor is nullary or takes one payload; payloads can themselves be
named algebraic types or functions. Constructor names must be unique within their
module, even across type declarations. Recursive types and multiple payload fields
are not supported yet. Public nonopaque types export all their constructors;
opacity hides all constructors outside the defining module. Every public
constructor payload must use public types.

A match evaluates its scrutinee once and selects the first matching arm in source
order. Only that arm's body is evaluated.
Constructor arms may bind the payload (`Some value`), ignore it (`Some _`), or
annotate it (`Some (value : I32)`). Nullary arms take no payload (`None`).
A bare lowercase name binds the whole value unless it names a visible constructor;
`_` is a whole-value wildcard. Pattern bindings are local to their arm, and all
arm results must have the same type. Constructors may be qualified. Nested
constructor patterns use parentheses, such as `Some (Ok value)`. Parentheses
also support annotations on whole/nested patterns: `Some ((Ok value) : Result<I32, String>)`.
Bindings must be unique within a pattern (`_` is not a binding).

Literal patterns support `Bool`, all concrete numeric types (including floats
and negative signed values), `String`, `Char`, and `Unit`, using the same literal
spelling/limits as expressions. Numeric patterns infer their type from the subject.
Float patterns use native equality: positive and negative zero are equal, while
NaN from arithmetic falls through literal arms. String
patterns compare contents; this does not add general polymorphic `=` expressions.
Boolean patterns `true`/`false` and the unit pattern `()` can establish complete
coverage. Numeric/String/Char patterns require a wildcard or binding catch-all for full
coverage, including inside constructor payloads.

Optional guards use `when` and must have type `Bool`:

```ocaml
let describe value = match value with
  | Some (Ok number) when number > 0 -> "positive"
  | Some (Ok _) -> "nonpositive"
  | Some (Err message) -> message
  | None -> "absent"
```

A guard sees that arm's pattern bindings and runs only after the entire pattern
matches. A false guard continues to the next arm. Constructing an IO value
does not execute it, and performing IO
inside a Bool guard requires the existing explicit unsafe runner.

Coverage is structural: all possible nested shapes must be covered, potentially
by several arms (for example, `Some true` and `Some false`). Guarded arms never
establish coverage, even with `when true`. Missing shapes and unreachable arms
subsumed by preceding unguarded patterns are errors. Guards are not constant-folded
for these diagnostics. Alternative (`p | q`) patterns and aliases are implemented
in match arms, function parameters, `fun` expressions, and `let*` bindings; see
[Alias and alternative patterns](#alias-and-alternative-patterns).
Nested **match expressions** work; parenthesize an inner match
to distinguish its arms from the outer match's arms. See `examples/Patterns.arem`.

`Core.Option` and `Core.Result` provide ordinary source-defined types and pure
helpers; neither is implicitly opened by Prelude. Use constructor selectors to
control visibility independently of the type name. Their types and first-order
helpers can be emitted in libraries; higher-order helpers still require executable
emission (`--emit-rust-bin`). Unconstrained polymorphic
value initializers still need concrete annotations. Native representation is an
Arem-specific Rust enum, not an automatic mapping to Rust's standard Option/Result.

## Alias and alternative patterns

Alternative patterns `p | q` bind the same set of names in every alternative,
with matching types (OCaml-style). Existing structural coverage and guard rules
compose unchanged.

Alias patterns bind a name to the whole pattern while keeping inner bindings
live: `x as Some (y)` binds both `x` (the whole value) and `y`.

Both forms appear in match arms, function parameters (including `fun`
expressions), `let*` bindings, and destructuring local value bindings such as
`let x as (a, b) = e in body`. Each parameter, `let*` pattern, or value-let
pattern must cover its full type on its own, and binding the same name twice —
within one pattern or across parameters — is an error. Names bound by
destructuring value-let patterns are monomorphic (like parameters and `let*`);
plain `let x = e` keeps the generalized local binding path.

## Approved designs (implementation pending)

These decisions are approved by the user but not yet implemented. They follow
existing syntax conventions and change no settled semantics. (Re-exports, the
macro bridge, alias/alternative patterns, and runtime-selected polymorphic
callables, once listed here, are implemented; see the [public open
extension](#re-exports-public-open-extension), [Rust macro
invocation](#rust-macro-invocation), [alias and alternative
patterns](#alias-and-alternative-patterns), and [initial native typed
executable backend](#initial-native-typed-executable-backend) sections.)

## Implementation milestones

Start with a small expression/binding subset, source spans, and diagnostics.
Then add parsing, inference, Rust emission, and an end-to-end executable test.
Only mark a feature implemented when tests exercise it.

The first lexical subset supports OCaml-style identifiers and keywords,
decimal integers, strings, characters, type variables, operators, delimiters,
`--` line comments, and nested `(* ... *)` comments. Spans are half-open UTF-8
byte offsets. Labelled and optional argument markers (`~` and `?`) are rejected. Additional lexical
forms (such as quoted strings and nondecimal numeric bases) are deferred.

The initial parser handles imports, let bindings (including positional and typed
parameters), local bindings, functions, conditionals, calls, literals, basic
infix operators, and annotations. Type syntax includes named/qualified types,
angle-bracket applications, type variables, and right-associative arrows. This
does not resolve modules or implement effects or Rust emission. Lexing an
operator does not imply that the parser or type checker supports it.

### Initial type checker

`aremc --check SOURCE.arem` loads and checks the reachable source-module graph,
printing inferred types for the entry file's own top-level bindings. It never
evaluates the program or writes generated code. A library entry does not require
`main`; if the entry defines `main`, it must have type `IO<Unit>` and cannot take
function parameters.

The current checker uses Hindley–Milner-style inference for the pure subset:

- Instantiate each use of a polymorphic let binding independently.
- Generalize completed let bindings only over variables not free in the current
  environment; function parameters and captured environment variables stay
  monomorphic. Generalization is currently for the pure subset only. Revisit
  restrictions before adding mutable effects and foreign primitives.
- Infer recursive functions monomorphically within their own definitions, then
  generalize them for subsequent uses. Reject recursive non-function values.
- Use sequential lexical scopes: a binding can see earlier bindings, and itself
  only with `rec`. Shadowing is supported; duplicate named parameters are rejected.
- Check optional parameter, result, function-type, and expression annotations.
  Annotation variables such as `'a` are flexible inference constraints, shared
  within a binding's annotations, not explicit universal quantifiers. A nested
  let binding introduces its own annotation-variable scope.
- Reject infinite types with an occurs check, mismatched types, unknown values,
  unknown type constructors, and incorrect constructor arities.

Builtin types include the ten concrete numeric types, `Bool`, `Str`, `String`, `Char`, and `Unit`,
and the callable constructor `FnOnce`. Import `MVar` from `Std.Concurrent`
and `IOVar` from `Std.Concurrent.IOVar`. `IO` is no longer builtin: open
`Core.IO` for its ordinary opaque
type and functions. Its unsafe runner is ordinary Arem source, not a primitive;
there is no safe source-level runner.

A quoted string literal has type `Str` and lowers to a Rust `&'static str`
literal without allocating. `String` is owned UTF-8 text. After
`open Alloc.String`, write `String.from "text"` to copy a `Str` into an owned
string. `String.from` also accepts `String`, `Char`, and `List<Char>` through
the `Alloc.String.From` trait. `String.concat` consumes two owned strings.
`Core.Char.to_str` returns an optional static `Str` for ASCII characters.
Use `Core.Char.encode_utf8` for allocation-free UTF-8 bytes from any `Char`;
see [Core's character functions](../Arem/Core/README.md#modules).

[Arithmetic and comparisons](operators.md) infer ordinary Core predicates with
independent operand types; arithmetic retains its associated output. Equality
uses PartialEq and ordering uses PartialOrd. Primitive numeric operands retain
same-type inference without promotions; boolean operators operate on Bool.
Literal magnitudes are lexed through the U64 maximum, then checked against
the selected numeric type (with signed minima handled through unary minus).
Defaults, arithmetic behavior, and explicit conversion functions are described above.

The checker additionally supports ordinary algebraic/wrapper/marker types, opacity,
qualified imported types, explicit foreign declarations, source-defined Monad
instances, [explicit Monad bounds for `Monad.pure`](library-traits.md#generic-associated-types-and-monad),
ordinary static traits, and ordinary trait-bound inference.
Blanket `open rust` imports and explicit higher-rank polymorphism are not
checked yet.
Unsupported features and unknown imported values are errors,
not silently accepted externals. A successful check is not a successful
transpilation and does not prove termination or any foreign function pure.

### Initial native Rust backend

`aremc --emit-rust SOURCE.arem` loads, checks, and lowers the project into one
self-contained Rust **library** file. Output goes to stdout unless `-o FILE`
is supplied. Output files must be new: existing files and symlinks are refused.
Checking and lowering finish before a file is created, so unsupported constructs
do not leave an output file or partial Rust on stdout.

The initial supported subset is deliberately narrower than the checker:

- Concrete scalar, `String`, owned tuple, owned record, and owned algebraic
  top-level values run through
  [explicit library initialization](library-data.md#strict-library-initialization).
  Only call-reachable functions are lowered;
  those functions may have ordinary trait-constrained type parameters and positional primitive,
  record, or algebraic parameters/results. Native Fn/FnOnce callback parameters
  retain independent Rust generic types and bounds. Public type declarations are also roots.
- Support literals, unary/binary operators, conditionals, local values (including
  monomorphic callback aliases), nonrecursive local functions and anonymous
  closures, optional annotations, fully applied named calls, recursion, and source
  imports. Rust signatures use ordinary multi-argument native functions for
  fully applied curried Arem calls.
- Callback calls retain their unary curried stages, including returned callback
  stages used locally. Forwarding moves the callable value; Fn calls borrow it
  and FnOnce calls consume it. Unary source functions can be native function items.
- Support generic records/enums and checked matches with guards; regular direct
  recursive layout edges are boxed. See [library data](library-data.md) for the
  Rust-facing API, collection support, and remaining recursion/pattern limits.
- Lower each live source file into a private generated Rust module. Use unique
  internal identifiers to preserve lexical scopes and shadowing. The entry
  file's final own `pub let` functions are re-exported as the public Rust API. Dependency
  namespaces are not yet a stable public Rust interface.
- Rust-compatible source names are preserved in exports, using raw identifiers
  for keywords such as `loop`. Names Rust cannot export, such as `self` or names
  containing apostrophes, are diagnosed instead of silently renamed. Internal
  parameter/local names are hygienically generated.
- Map numeric types to their matching native Rust types, `Bool` to `bool`, `String` to owned Rust `String`, `Char` to
  `char`, and `Unit` to `()`. Native Rust callers can call these functions
  directly; this is not a C ABI. Shared references use `&Type`.
- Local reads use native Rust ownership, without hidden clones. Borrow with
  `&value`; rustc checks moves, lifetimes, and reference escapes.
- Evaluate calls and local values strictly. The initial lowering follows Rust's
  left-to-right argument evaluation, consistent with the approved language-wide
  order. Conditional branches and `&&`/`||` retain their normal short-circuit
  behavior.
- Use native Rust arithmetic trait calls for addition, subtraction,
  multiplication, division, and negation, inheriting Rust's overflow-check
  configuration. Integer division traps remain panics with checks disabled.
  Floats use native IEEE arithmetic and partial comparisons.

Contiguous returned function literals may also be fully applied as positional
arguments; generated Rust still validates each explicit Fn/FnOnce capture contract.
See [library traits](library-traits.md) for native static traits and pure bridges.

Statically known named functions can be partially applied locally, retaining
their checked curry stages and ownership contracts.

Exports can return a single statically known closure as Rust `impl Fn` or
`impl FnOnce`. An explicit callable result annotation keeps the Rust return stage.
Callable data and nested return signatures, recursive or independently polymorphic local functions,
unapplied multi-argument function items, top-level initialization of other owned layouts,
generic-associated-type library contracts, Rust imports, foreign calls, and IO entry points are rejected by the
backend. A successful type check does not imply a supported lowering.
See [native library callbacks](library-callables.md) for the supported pure
parameter ABI and callback representation.

The first tree-shaking pass resolves calls using definition-site environments,
not just names, then traverses the native function graph. Every final own entry
export is a root because an external Rust host may call any public export.
Uncalled imported functions and entire dead implementation modules are omitted;
unreferenced shadowed definitions are not roots. Recursive/shared callees are
emitted once. Dead non-entry public types, traits, and implementation targets
are omitted with the uncalled generic definitions they carry. Conditional
branches are conservatively traversed, without constant folding or dropping
unused strict local initializers. All loaded source is parsed
and type-checked first, so unreachable type/name errors remain errors. Unused
well-typed function bodies outside this backend's subset need not be lowered.

This is a limited first step toward the long-term reachability goal, not complete
whole-program tree shaking. See [the roadmap](roadmap.md) for executable roots,
types/traits, specialization, effects, matching, and Rust macro requirements.

Library integration tests compile emitted libraries with `rustc`, link them into
separate Rust host programs, and execute assertions. A Rust host calling pure
generated functions is supported. Rust calls through IO use the separate
executable backend and explicit foreign declarations.

### Initial native typed executable backend

`aremc --emit-rust-bin SOURCE.arem` emits self-contained executable Rust source.
It shares checking, source loading, output protection, and diagnostics with library
emission, but uses a separate lowering pipeline. The entry module must define an
`IO<Unit>` action named `main`.

- Primitive values retain their native Rust representations. Function values use
  lifetime-aware typed `Box<dyn Fn(A) -> B>` closures, or `FnOnce`
  closures for `FnOnce<'a, 'b>` and `fun once`. Ordinary source-defined algebraic
  types lower to typed Rust enums. Core.Result maps to Rust Result, and Core.IO
  uses a deferred-thunk wrapper. The hosted backend uses boxed general callables.
  There is no erased universal value type or interpreter.
- Function definitions are specialized at use sites, including higher-order
  functions, local functions, and polymorphic callable aliases/partial applications. Definition-site
  environments preserve lexical shadowing across modules.
- `let rec` functions use concrete typed Rust functions. Calls that supply all
  declared parameters to a statically known recursive binding, including calls
  between mutual-recursion members, do not allocate callable stages. Unary calls
  pass captures directly; curried calls statically invoke inline Rust closures,
  running each stage before evaluating the next argument. Concrete local
  [non-escaping partials](higher-order.md#strict-initialization-not-re-evaluation)
  can also use inline closures; escaping callable values use the boxed layout.
  The curried optimization also applies to recursive multi-parameter function literals.
  Local/imported recursion, curried calls, higher-order recursive references,
  and recursive IO-producing functions are supported. Identical recursive
  specializations share generated code when their definition, concrete type,
  substitutions, and capture environment agree. Unused recursive definitions
  need not be lowered, but are still type-checked.
- Function literals/definitions can be specialized because constructing them does
  not evaluate their bodies. Other strict initializers execute once in the
  specified module/source order, even if their results are unused.
- `let* value = action in body` is desugared to a call of the selected standard
  Monad implementation's ordinary generic bind. A locally bound `bind` does
  not change dispatch. User-defined instances work, but unresolved instance
  constraints are not generalized. For the bundled `Core.IO` bind, executable
  lowering stores the continuation inline in the deferred action. A bind
  supplied directly to `unsafe_perform_io`, or run while executing another
  bind, sequences its action and continuation without boxing an intermediate
  action.
  Concrete local actions built with `pure`, `defer` of a function literal, or
  a known IO bind can also keep their thunks inline when consumed only by
  the bundled runner or known IO binds. Construction remains strict and
  execution consumes the action. Actions used as general values retain the
  boxed representation.
- `Core.IO` exports `pure : 'a -> IO<'a>`,
  `bind : IO<'a> -> FnOnce<FnOnce<'a, IO<'b>>, IO<'b>>`, and
  defer and `unsafe_perform_io`. Std.IO provides fallible console output.
  There are no private injected IO primitive names.
- The runtime evaluates only the final entry module's own `main` after strict
   initialization. An unused action has no effects; executing an action consumes
   it. Repeat effects by rebuilding actions. Bind does not invoke its continuation during construction.
- Output writes and flushes a line to stdout. Its Rust Result is returned to
  the program. Integer overflow and division panics follow Rust behavior.

Eligible polymorphic callable bindings use typed staging: arguments and strict
initializer prefixes run once, while the remaining statically known function is
specialized at use sites. Consuming bindings retain native move ownership across
different type instantiations. Runtime-selected callables (for example,
`let selected = if condition then identity else bump`) are monomorphized at
the binding site and get one concrete callable type shared by all uses; a
selection left unconstrained by any use fails type checking with a
concrete-type diagnostic. See [currying and higher-order bindings](higher-order.md).

[Strict non-callable values](higher-order.md#value-restriction) have one
storage type. Unresolved concrete closure types,
mutable references, borrowed Rust bridge results, and blanket Rust imports
are explicitly unsupported in this initial subset.
Annotating a partial application's function type can make it concrete. Unsupported
lowering is diagnosed before output creation; native ownership, lifetimes, and
Rust interoperability contracts are subsequently validated by rustc. `--check`
does not perform borrow checking. Generic trait-method specialization and pure
Rust bridges are described in [traits](traits.md).
Executable tests compile emitted Rust with warnings denied, then verify deferred
effects, sequencing, action reconstruction, ownership failures, and scopes. Numeric tests cover both
overflow-check settings independently of optimization, including runtime
literal-only arithmetic, division traps, and unchanged IEEE floating behavior.
The initial runtime does not guarantee stack-safe execution of deeply nested binds.
Executable lowering turns eligible direct self-tail calls in native unary
functions into Rust loop iterations. A scalar or tuple of scalars can carry
state across iterations. Branches and scalar local bindings can lead to a back
edge when the replacement argument is scalar and no owned temporaries must stay
alive across the call. Fully applied curried self-tail calls can also loop when
all stages are reusable and their distinct, bare parameters have eligible state
types. The final stage evaluates every replacement argument left to right using
the current state, then updates the state as a tuple. Partial application keeps
its ordinary staging. A mutual-recursion group of reusable unary functions with
the same result type and eligible argument types can use a shared loop. Its state
tags the next member and carries that member's argument, which can have a different
type from the other members' arguments. Calls that still need their frames,
including mutual calls between curried functions, use the Rust stack. Runtime
recursion depth is separate from the compiler's 128-level template-specialization
nesting limit. Recursion is monomorphic inside its own definition, as in the
checker; separate uses may specialize a generalized
function at different concrete types. Mutual recursion is supported with `let
rec a ... and b ...` chains, where every member is monomorphic and must be
annotated with a concrete type (polymorphic mutual members are diagnosed, and
a single `let rec` member may still specialize lazily). See
`examples/Recursive.arem` for pure and IO-producing recursion.
