# Long-term language and code-generation goals

These are user-requested goals, not claims of implemented features or settled
surface syntax. Continue gathering design decisions as each feature is introduced.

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
deduplication. Conditional edges remain conservative. A unified specialization
graph, type/trait pruning, and macro references remain future work.

The separate typed executable backend now specializes nonrecursive function
definitions at use sites and preserves strict dependency/source-order
initialization before running IO main. It does not yet provide a shared,
deduplicated specialization graph, recursive specialization, or type/trait pruning.

## Switch / match / case expressions

Support expression-oriented branching over values and patterns, consistent with
Arem's OCaml-inspired syntax and pure type system. The exact spelling (`match`,
`case`, `switch`, or aliases) has not been settled. Do not introduce three separate
constructs or C-style fallthrough without a design decision.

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

The lexer already recognizes `match` and `with`, but no matching expression is
parsed, checked, or emitted yet.

## Calling Rust macros

Provide an explicit Rust macro bridge, not arbitrary source-string concatenation.
Invocation/import syntax and the first supported macro subset require design work.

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

No Rust macro invocation syntax or expansion is implemented yet.
