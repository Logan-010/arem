# Long-term language and code-generation goals

These are user-requested goals, not blanket claims of implemented features or
settled syntax. Each section distinguishes approved requirements from open
decisions. Continue gathering design decisions as each feature is introduced.

## Fixed-width numbers and trait-generic math

The approved long-term numeric model replaces the single provisional `Int` with
fixed-width native Rust numeric types:

| Arem types | Rust types / literal suffixes |
| --- | --- |
| `U64`, `U32`, `U16`, `U8` | `u64`, `u32`, `u16`, `u8` |
| `I64`, `I32`, `I16`, `I8` | `i64`, `i32`, `i16`, `i8` |
| `F64`, `F32` | `f64`, `f32` |

Support Rust-style suffixed literals such as `1u64`, `1i32`, `1.0f64`, and
`1.0f32`, with checking against the selected type's width and signedness.
Standard-library math functions should be generic using Rust traits and
operation-appropriate bounds, not a collection of helpers fixed to `Int`.
Integrate those bounds with native Rust trait/generic interoperability and typed
lowering; do not substitute erased runtime numeric values for native types.

- Implemented: numeric suffixes, decimal/scientific float literals, contextual
  inference, range diagnostics, numeric patterns, and corresponding native types
  in both Rust backends.
- Generalize numeric/comparison helpers and operators through traits. Define
  suitable capabilities per operation rather than assuming unsigned, signed,
  and floating-point values support identical operations.
- Approved and implemented: contextual inference with I32/F64 defaults at module
  boundaries, no implicit promotions, Rust-profile integer arithmetic, native float
  arithmetic/partial comparisons, and removal of the Int builtin. Do not assume Rust's
  floats implement total `Ord` or that all numeric types have signed `abs`.
- Test width/range boundaries, suffix errors, float literals, generic trait
  constraints, and concrete generated Rust types.

The concrete numeric foundation and [Ord-generic Core.Cmp/Prelude min/max](comparison.md)
are implemented, along with Signed-generic Core.Num and Prelude abs/signum.
Core.Num also provides independent Zero and One capabilities.
[Core.Num.Convert](numeric-traits.md#explicit-conversions) provides explicit
lossless and checked conversions.
[Trait-driven operator inference](operators.md) is implemented without erasing
native numeric types.

The [numeric-trait design](numeric-traits.md) records the next approved direction:
inline bounds and inferred predicates, Core bridges to Rust arithmetic traits,
explicit numeric capabilities, and Rust-profile overflow behavior. Both backends
now implement the overflow migration using native Rust arithmetic trait calls;
ordinary generic headers are now checked, with inferred predicates and qualified
associated projections. Executable generic dispatch, initial Rust trait bridges,
and ordinary static [library trait contracts](library-traits.md) are implemented;
operator syntax now infers arithmetic/comparison predicates and associated
outputs while retaining contextual primitive literal inference.

## Generate only what is needed

Avoid emitting the whole standard library or every function in every imported
module. Ultimately track reachable functions, types, trait implementations,
generic specializations, macro-generated items, and runtime support.

- Library roots include the public exports required by the host. The current
  backend conservatively roots every final own `pub let` export of the entry file.
- Executable roots will include `main` and the IO runtime it actually needs.
  Strict top-level initialization must retain its required execution and ordering.
- Resolve definition identities before reachability so shadowed names, imports,
  recursion, and shared helpers cannot produce incorrect edges.
- Account conservatively for closures, callbacks, trait/dynamic dispatch, foreign
  code, and macros. A reference escape is not evidence that a definition is dead.
- Preserve semantics: unused expressions may still diverge, panic, or perform
  effects. Do not equate an unused result with a removable computation.
- Validate source before optimization; dead code is not a way to hide malformed
  source or type errors.
- Add inspectable reachability information and generated-code regression tests
  as the compiler's intermediate representation grows.

**Implemented foundation:** native first-order function reachability, dead
implementation-module omission, stable output, and recursive/shared-callee
deduplication. Dead non-entry public types, traits, implementation targets, and
uncalled generic definitions are pruned in the library backend; the executable
backend emits only the foreign-trait bridges its used methods require while
retaining Rust-side validation of every declared foreign implementation.
Conditional edges remain conservative. A unified specialization graph remains
future work. (`foreign macro` needs no
reachability work: declarations are module-local and expand in place at their
annotated invocations.)

The separate typed executable backend specializes function definitions at use
sites and preserves strict dependency/source-order initialization before running
IO main. Recursive functions use concrete typed closure factories with explicit
immutable captures, deduplicated per definition/type/substitutions/capture
environment. A shared specialization graph for all functions remains future
work; runtime recursion is not guaranteed stack-safe.

## Switch / match / case expressions

Support expression-oriented branching over values and patterns, consistent with
Arem's OCaml-inspired syntax and pure type system. The selected spelling is
`match value with | Constructor payload -> expression`, not separate switch/case
constructs or C-style fallthrough.

- Evaluate the scrutinee exactly once and scope arm bindings locally.
- Unify arm result types; define guard ordering and guard typing.
- Add constructor/destructuring patterns alongside algebraic types, enabling
  faithful `Core` Option/Result APIs.
- Diagnose non-exhaustive and unreachable arms; distinguish guarded arms from
  unconditional coverage.
- Specify literal, wildcard, binding, nested, and alternative patterns in stages.
- Lower to Rust `match` where appropriate, preserving strict evaluation, spans,
  ownership/sharing, and action construction rather than premature IO execution.
- Share patterns with the formatter, documentation tooling, and language server.

**Implemented foundation:** generic algebraic types, nullary/single-payload
constructors, exhaustive multi-arm matching, nested constructor/literal patterns,
Bool `when` guards, whole-value binding/wildcard catch-alls, and structural
unreachable-arm diagnostics. Guarded arms do not establish coverage.
`Core.Option` and `Core.Result` use these ordinary language facilities. The
executable backend emits typed Rust enums and match expressions. Alternative
patterns and aliases are implemented in match arms, function parameters, and
`let*` bindings, and destructuring value-let bindings (see [alias and
alternative patterns](language.md#alias-and-alternative-patterns));
mutual/type-changing recursion and stack-safe execution remain deferred. Direct regular recursive data types and `Alloc.List` are
implemented; see [library data](library-data.md).

## Calling Rust macros

Provide an explicit Rust macro bridge, not arbitrary source-string concatenation.

**Implemented:** module-local `foreign macro` and `foreign pure macro`
declarations, annotated invocations, deferred IO by default, strict
exactly-once argument bindings, and lexical `unsafe (...)` expressions; see
[language.md](language.md#rust-macro-invocation). The items below extend the
bridge beyond that first subset.

- Resolve macro paths and Cargo dependencies, including `macro_rules!` and
  procedural macro crates as supported subsets are introduced.
- Preserve token trees, balanced delimiters, hygiene, and useful source locations.
- Specify expression versus item/type-producing expansions and how their Rust
  types/interfaces become known to the Arem checker.
- Runtime effects from expanded Rust code must respect the foreign `IO` boundary.
  Do not infer purity from a macro's name; a pure runtime escape must remain the
  explicit `unsafe_perform_io` contract.
- Compile-time/procedural macros can execute host code and access files or the
  environment. Their build-time trust/effects are separate from the program's IO
  monad and must be documented and controlled explicitly.
- Preserve argument evaluation counts/order; include macro-generated references
  in reachability rather than incorrectly pruning their dependencies.
- Add compilation, hygiene, diagnostics, and effect-boundary tests before claiming
  compatibility with a particular Rust macro family.
