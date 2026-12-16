# Arem language design

This document separates approved requirements from open decisions. Examples are
design sketches, not a claim that the compiler can compile them yet.

## Approved requirements

### Syntax and types

- Follow OCaml syntax closely, including positional, curried function arguments.
- Do not support optional or labelled arguments.
- Infer types by default; allow explicit type annotations.
- Evaluate strictly, not lazily. Exact argument evaluation order remains open.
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
Final integer representation and type-name conventions beyond the approved
`IO<Unit>` spelling remain open. The initial checker subset is described below;
its provisional builtin spellings do not settle the final Rust representation.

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

Bind syntax, scheduling, exception behavior, and the detailed unsafe
escape-hatch rules remain open. In particular,
`MVar` requires a concurrency/blocking policy, not just a mutable-cell wrapper.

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

### Standard library

- `Core` is Arem's standard library, with PascalCase module names, Rust-inspired
  organization, and a planned trait-centric API. It is not the Rust `core` crate, nor a promise of
  Rust API parity or Rust's allocation-free `no_std` boundary.
- Keep native traits, primitive operations, optional/error types, iteration,
  formatting, and the effect/concurrency facilities in the standard-library plan.
  Language/compiler support must precede exposing their APIs.

The initial `Core/` sources provide pure `Core.Bool`, `Core.Cmp`, and `Core.Num`
functions, plus explicit forwarding bindings in `Core.Prelude`. `open Core`
loads an empty root module; child modules and the prelude must be opened
explicitly. There is no automatic value prelude in this bootstrap implementation.
Builtin types remain compiler-known independently of value imports, with their
arities/native mappings in the shared standard-library type catalog.

Bundle registered `.arem` sources into the compiler. The reserved PascalCase
`Core` prefix resolves only through this registry, independently of project roots
and the compiler executable's location. Unknown modules are errors; local files
must not replace standard modules. Bundled modules use virtual source IDs such
as `Core/Cmp.arem` and carry source text for diagnostics. Core sources pass
through the normal parser, type checker, and Rust backend, not trusted foreign
function declarations. Rebuild the tools after changing bundled sources.

Current numeric/comparison helpers are `Int`-specific, pending native trait and
generic backend support. `abs` inherits the backend's checked-i64 overflow
behavior. Boolean helper calls evaluate both arguments strictly; only the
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

The first `aremdoc` command renders one parsed module as static HTML with binding
navigation, explicit signatures, and escaped plain-text comments. It does not
resolve imports or validate types; output must not be mistaken for a successful
compilation. Inferred signatures, Markdown, cross-links, project-wide discovery,
type/trait documentation, and documentation tests remain planned work.

### Traits (core requirement)

- Native Rust-style traits are a main component of Arem, not an optional foreign
  import feature. Arem must eventually support declaring traits, implementing
  them for types, and using trait-constrained functions.
- Keep native traits and imported Rust traits in the compiler design; do not
  replace this requirement with OCaml functors or a foreign-functions-only bridge.
- Trait declaration/implementation syntax, bounds, associated items, coherence,
  method resolution, dispatch, and Rust trait compatibility need a dedicated
  design milestone. No trait syntax is implemented or settled yet.

### Modules

- One module per `.arem` source file.
- `open Module` loads `Module.arem`.
- `open Module.Sub` loads `Module/Sub.arem`.
- Use Rust-compatible module organization and lower to Rust modules.
- Distinguish `open rust ...` from an Arem source-module import.

The explicit source paths above are authoritative: do not silently lowercase
them or substitute Rust's `mod.rs` lookup rules. Naming conversion for emitted
Rust, final visibility syntax, and cyclic-module support still need design work.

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
- `open Module.Sub` makes that module's exported values available both as
  unqualified names and as `Module.Sub.value`. Names become available at the
  `open` declaration, not before it.
- In the absence of visibility syntax, export each module's own top-level value
  bindings, using its last own definition of a repeated name. Merely opening a
  dependency does not re-export that dependency's values.
- Later opens and local bindings shadow earlier unqualified names. Qualified
  names retain their module association. An `open` can shadow a module's own
  name for subsequent expressions without changing that module's own exports.
- Validate only the entry source's own `main` as the program entry point; a
  dependency's ordinary function named `main` is not a program entry point.

These policies cover value imports, not user-defined type/trait exports or a
settled privacy/re-export system. The compiler's in-memory `check(source)` helper
still checks only a standalone source string; use `project::check_file` to load
and check a file graph.

## Implementation milestones

Start with a small expression/binding subset, source spans, and diagnostics.
Then add parsing, inference, Rust emission, and an end-to-end executable test.
Only mark a feature implemented when tests exercise it.

The first lexical subset supports OCaml-style identifiers and keywords,
decimal integers, strings, characters, type variables, operators, delimiters,
`--` line comments, and nested `(* ... *)` comments. Spans are half-open UTF-8
byte offsets. Labelled and optional argument markers (`~` and `?`) are rejected. Additional lexical
forms (such as floats, quoted strings, and numeric bases) are deferred.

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

Initial builtin type spellings are `Int`, `Bool`, `String`, `Char`, and `Unit`,
plus the unary type constructors `IO`, `IOVar`, and `MVar`. The latter are
annotation types only: no action constructors, mutable operations, safe runners,
or `unsafe_perform_io` primitive are implemented yet.

Arithmetic and comparisons currently operate on `Int`; boolean operators operate
on `Bool`. In particular, `=` and `<>` do not yet implement polymorphic equality.
Trait-based operator resolution is deferred, not replaced with this fixed set of
rules. Integer literals retain the lexer's provisional signed-64-bit bound;
final runtime representation and overflow semantics remain open. The initial
backend's concrete behavior is described below.

Rust imports, foreign calls, user-defined types, qualified type resolution,
trait constraints, mutual recursion, and explicit higher-rank polymorphism are
not checked yet. Unsupported features and unknown imported values are errors,
not silently accepted externals. A successful check is not a successful
transpilation and does not prove termination or any foreign function pure.

### Initial native Rust backend

`aremc --emit-rust SOURCE.arem` loads, checks, and lowers the project into one
self-contained Rust **library** file. Output goes to stdout unless `-o FILE`
is supplied. Output files must be new: existing files and symlinks are refused.
Checking and lowering finish before a file is created, so unsupported constructs
do not leave an output file or partial Rust on stdout.

The initial supported subset is deliberately narrower than the checker:

- Loaded top-level bindings must be function declarations: strict top-level value
  initialization is not implemented. Only call-reachable functions are lowered;
  those functions must be monomorphic with positional primitive parameters/results.
- Support literals, unary/binary operators, conditionals, local non-function
  values, optional annotations, fully applied named calls, recursion, and source
  imports. Rust signatures use ordinary multi-argument native functions for
  fully applied curried Arem calls.
- Lower each live source file into a private generated Rust module. Use unique
  internal identifiers to preserve lexical scopes and shadowing. The entry
  file's final own functions are re-exported as the public Rust API. Dependency
  namespaces are not yet a stable public Rust interface.
- Rust-compatible source names are preserved in exports, using raw identifiers
  for keywords such as `loop`. Names Rust cannot export, such as `self` or names
  containing apostrophes, are diagnosed instead of silently renamed. Internal
  parameter/local names are hygienically generated.
- Map `Int` to `i64`, `Bool` to `bool`, `String` to owned Rust `String`, `Char` to
  `char`, and `Unit` to `()`. Native Rust callers can call these functions
  directly; this is not a C ABI or a settled foreign ownership/borrowing model.
- Clone local values on reads to preserve pure reuse, including owned strings.
  This is a simple initial implementation, not the final persistent-value or
  sharing strategy.
- Evaluate calls and local values strictly. The initial lowering follows Rust's
  left-to-right argument evaluation. Conditional branches and `&&`/`||` retain
  their normal short-circuit behavior. Exact language-wide evaluation-order
  guarantees still need to be settled before effectful execution is implemented.
- Use checked integer addition, subtraction, multiplication, division, and
  negation. Overflow and division by zero panic even when Rust's overflow checks
  are disabled. This makes the prototype independent of build profile, without
  settling final language-wide numeric/error semantics.

Reachable polymorphic functions, higher-order signatures, anonymous/local functions,
first-class function values, partial applications, top-level value initialization,
traits, Rust imports, foreign calls, and IO entry points are rejected by the
backend. A successful type check does not imply a supported lowering.

The first tree-shaking pass resolves calls using definition-site environments,
not just names, then traverses the native function graph. Every final own entry
export is a root because an external Rust host may call any public export.
Uncalled imported functions and entire dead implementation modules are omitted;
unreferenced shadowed definitions are not roots. Recursive/shared callees are
emitted once. Conditional branches are conservatively traversed, without constant
folding or dropping unused strict local initializers. All loaded source is parsed
and type-checked first, so unreachable type/name errors remain errors. Unused
well-typed function bodies outside this backend's subset need not be lowered.

This is a limited first step toward the long-term reachability goal, not complete
whole-program tree shaking. See [the roadmap](roadmap.md) for executable roots,
types/traits, specialization, effects, matching, and Rust macro requirements.

There is no generated IO runner or Arem executable entry point yet. Integration
tests compile emitted libraries with `rustc`, link them into separate Rust host
programs, and execute assertions. A Rust host calling pure generated functions
is supported; calling foreign Rust code from Arem through IO remains future work.
