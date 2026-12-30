# Arem implementation plan

Work in small, tested milestones. Resolve language-design questions with the
user before treating a proposed syntax or semantic rule as settled.

## 0. Workspace foundation

- [x] Inspect the existing repository and preserve the four binary crates.
- [x] Correct workspace member paths to use `bin/`.
- [x] Correct Nix package paths and build from the workspace root.
- [x] Document development commands and current placeholder status.
- [x] Verify workspace checks, tests, formatting, and linting.
- [x] Verify Nix package builds. All five packages (`aremc`, `aremgo`,
  `aremdoc`, `aremfmt`, `aremlsp`) build with `nix build` after moving
  `cargoBuildOptions` to naersk's function form.
- [x] Expose the packaged Arem tools and an offline downstream package builder
  from the Fenix/Naersk flake.

## 1. Language design (requires user input)

- [x] Agree on the first runnable program and OCaml-inspired syntax.
- [x] Define the initial expression, binding, function, and type subset.
- [x] Choose inferred types by default with optional annotations.
- [x] Record fixed-width numeric types, Rust-style literal suffixes, and Rust-trait-generic math as the target numeric model.
- [x] Define evaluation order, recursion, and runtime representation.
- [x] Choose strict, left-to-right evaluation and source-order top-level initialization.
- [x] Set the entry point to `let main : IO<Unit> = ...`.
- [x] Adopt snake_case value/function naming and `unsafe_perform_io`.
- [x] Choose an IO monad, evaluated only through main in safe code.
- [x] Require IO for Rust calls, with an explicitly unsafe purity escape hatch.
- [x] Require IOVar and MVar-style mutable facilities inside IO.
- [x] Define Rust imports, type mapping, ownership, and the purity boundary.
- [x] Define module resolution, visibility, and project layout.
- [x] Record approved decisions and executable examples in `docs/language.md`.
- [x] Record approved requirements and distinguish unresolved details in `docs/language.md`.
- [x] Record native Rust-style traits as a core language requirement.
- [x] Identify `Core/` as Arem's Rust-inspired PascalCase standard library.
- [x] Record tree shaking, matching expressions, and Rust macro calls as long-term goals in `docs/roadmap.md`.
- [x] Design native trait declarations, implementations, bounds, and Rust interoperability.
- [x] Add `--` line comments alongside nested OCaml block comments.
- [x] Record `aremdoc` as a required app and document its initial comment convention.

## 2. Compiler vertical slice (`aremc`)

### Active objective: compiler completion before other tooling

**Status: shipped as v0.1.0.** The compiler is released at the annotated tag
`v0.1.0` with a [changelog](CHANGELOG.md). README documents installation,
releases, and the v0.1 limitations.

IO and library tiers revision: remove `throws`/`catch` and the executable
exception runtime. Fallible foreign actions return native
`IO<Result<T, E>>`. Core comparison evidence and Prelude are allocation-free;
`Alloc.List` owns boxed lists and `Alloc.String` owns String evidence.
`--emit-rust --no-std --bundled Core.IO` exports concrete inline thunks.
The hosted executable backend still boxes general callable values. User
libraries support deferred IO factories and direct owned IO parameters.
See `docs/ffi.md`.

1. [x] Validate the existing products/tuple-backed-list work without discarding it.
   Baseline: 544 workspace tests pass serially; formatting and diff checks pass.
   Log: `target/compiler-completion-tests.log`.
2. [x] Complete generic operators/numeric traits and constrained Rust-library exports.
   - [x] Add pure foreign-trait library bounds, projections, calls, concrete foreign
     types, and unconditional Rust validation of foreign implementation evidence.
    - [x] Emit ordinary static Arem traits/implementations as Rust source APIs.
    - [x] Lower generic associated types, including the bundled Monad API and
      concrete source implementations used by library `let*`.
   - [x] Infer operator predicates, preserve associated outputs and literal
     defaults, and verify generated Rust in both backends.
   - [x] Generalize Core.Cmp min/max via Ord, preserve consuming Prelude stages,
     and verify executable partials plus separate hosted/no_std Rust consumers.
    - [x] Generalize Core.Num and Prelude abs/signum through Signed, preserving
      Rust-profile overflow and native IEEE signed-zero and NaN semantics.
    - [x] Add independent Core.Num Zero and One traits for all primitive numeric
      types and verify executable dispatch and separate `no_std` Rust consumers.
     - [x] Add explicit Core.Num.Convert lossless and checked conversions with
       native Rust From/TryFrom bounds and associated errors; verify both backends.
     - [x] Preserve explicit operator bounds such as `Add<'rhs, Output = 'out>` in
       executable specialization and native Rust library signatures.
3. [x] Close library/executable gaps for higher-order functions, callable data,
   partial application, IO exports, and strict module initialization.
   - [x] Fully apply contiguous returned function literals as native Rust arguments
     while retaining explicit Fn/FnOnce ownership checks and strict prefixes.
   - [x] Add native Fn/FnOnce callback parameters, curried callback calls,
     forwarding, and unary function items; verify separate Rust consumers and
     ownership compile-fail tests without boxing or hidden bounds.
   - [x] Lower anonymous closures and nonrecursive local functions without
     boxing, preserving consuming stages, lexical scope, and strict evaluation.
   - [x] Lower local partial applications of statically resolved named
     functions, with strict argument evaluation and consuming captures.
    - [x] Export single-stage statically known closures as Rust `impl Fn` or
      `impl FnOnce` and test separate consumers, borrowed captures, and moves.
    - [x] Export statically known two-stage callables and verify evaluation
      order and per-stage `FnOnce` ownership in separate Rust consumers.
    - [x] Select single-stage callables through `if` and `match` without boxing,
      preserving `Fn` reuse and `FnOnce` consumption for Rust consumers.
    - [x] Select two-stage callables through `if` and `match` without boxing;
      verify branch evaluation and per-stage ownership in separate Rust consumers.
   - [x] Lower single-stage callable record fields to boxed Rust `Fn` and
     `FnOnce` fields; verify reuse and move errors in a separate consumer.
    - [x] Export statically known deferred IO actions through inline thunks;
      verify strict construction, separate Rust execution, and native Result.
    - [x] Export effectful `pub foreign` declarations as deferred IO factories;
      verify no call at construction and native Result in a separate consumer.
   - [x] Select deferred IO actions through `if` and `match` using an inline
     representation; verify strict selection and deferred native Result in Rust.
   - [x] Store owned deferred IO in record fields and verify construction,
     updates, native Result, and single consumption in Rust.
    - [x] Accept direct owned IO parameters without boxing or requiring
      `'static`, and verify deferred forwarding and single consumption in Rust.
    - [x] Preserve consecutive IO layers in direct library parameters and
      results; verify each layer's deferral and native Result in Rust.
    - [x] Preserve nested IO results of native Rust callbacks, including
      curried and consuming callbacks; verify deferral and native Result.
    - [x] Pass nested IO inputs to Rust callbacks without running them or
      requiring `'static` captures; verify both layers and native Result.
   - [x] Add explicit, source-ordered scalar library initialization and
     verify independent instances from a separate Rust consumer.
   - [x] Expose functions that read initialized scalar values as instance
     methods, including transitive and cross-module reads.
   - [x] Store an owned `String` per instance and verify that Rust borrows
     the original buffer without cloning or rerunning initialization.
    - [x] Store concrete owned records per instance and verify that accessors
      and instance methods borrow the same record without cloning.
    - [x] Store concrete owned algebraic values per instance and verify source
      order and borrowed payloads without cloning in a separate Rust consumer.
    - [x] Store concrete owned tuples per instance and verify source order and
      borrowed elements without cloning in a separate Rust consumer.
    - [x] Let native Rust trait methods borrow initialized instance state and
      verify independent instances and once-only initialization in a separate consumer.
    - [x] Forward the supplied instance through generic Arem trait calls,
      including transitive dispatch and stateful `let*`.
4. [x] Finish borrowing/lifetimes, generic Monad constraints,
    and polymorphic-value contracts; record design decisions before implementation.
   - [x] Lower explicit record and binding lifetimes in Rust libraries and
     verify valid borrowed fields and rejected escapes in separate consumers.
    - [x] Lower borrowed record lifetimes in generated executables and verify
      independent valid borrows and rejected escapes.
    - [x] Add explicit environment lifetimes for stored `Fn` and `FnOnce` fields;
      verify independent borrows and reject escapes in both backends.
    - [x] Lower opaque foreign types with positional type parameters in both
      backends and export native generic Rust aliases.
     - [x] Preserve explicit lifetimes on opaque Rust-backed types in library
       aliases and signatures; verify independent borrows and reject escapes.
      - [x] Preserve explicit lifetimes in algebraic variant payloads and
        verify independent borrows and rejected escapes in both backends.
      - [x] Emit lifetime and type outlives bounds on records and algebraic
        types; verify valid and rejected borrows in generated Rust.
      - [x] Emit explicit outlives bounds on module-level Rust-library
        functions and verify valid reborrows and rejected violations.
      - [x] Preserve function outlives bounds in fully applied executable
        specializations and verify valid reborrows and rejected violations.
      - [x] Preserve outlives bounds on Rust-library partial applications and
        verify valid borrowed captures and rejected escapes.
      - [x] Preserve outlives bounds on concrete named executable partial
        applications and verify valid borrowed captures and rejected escapes.
   - [x] Check and export explicitly Monad-bounded `Monad.pure` functions that
     return `Monad.Action`, and link separate Rust consumers.
   - [x] Specialize calls to those functions from concrete `Monad.Action`
     annotations and run an executable using source and IO instances.
   - [x] Check generic `let*` under explicit Monad bounds and verify native
     `FnOnce` continuations with a separate Rust consumer.
   - [x] Infer `let*` Monad bounds for a named generic input action family
     and reject ambiguous or incompatible families.
   - [x] Enforce one storage type for strict non-callable bindings and verify
     that incompatible uses are rejected without initializer replay.
5. [x] Add release-contract documentation and CI; validate executable programs,
    separate Rust consumers, ownership failures, and diagnostics for all promised APIs.
    - [x] Add compiler-contract CI for locked workspace tests, generated Rust
      consumers, formatting, strict Clippy, and whitespace checks.
   - [x] Define the bounded [v0.1 acceptance matrix](docs/v0.1-acceptance.md)
     and link a hosted Rust consumer that runs deferred IO from initialized state.
   - [x] Link a separate Rust consumer to a `no_std` instance method returning
     deferred foreign IO with native `Result`.
   - [x] Verify rustc rejects a deferred action used after its borrowed instance
     is dropped.
    - [x] Close the checks in the matrix and record the passing
      [release-candidate CI run](https://github.com/Logan-010/arem/actions/runs/50894835454).

Do not expand aremgo/aremfmt/aremlsp/aremdoc while this objective is active.
Remaining language/API proposals awaiting approval are recorded in
`docs/compiler-completion.md`; they are not settled language rules.

Validation for the delivered compiler-contract slice: **574 tests pass across 28
workspace suites**, including 20 new library-trait regressions. Locked workspace
tests, strict Clippy, formatting, and `git diff --check` pass. Full test log:
`target/compiler-traits-workspace-tests.log`. CI configuration is added but has
not been executed on GitHub from this session. Steps 2–5 remain open as listed.

Operator-inference follow-up: **591 tests pass across 29 workspace suites**, with
17 new regressions for inferred/explicit predicates, independent operands,
associated outputs, primitive literal widths/defaulting, imported/local partials,
ownership contracts, IEEE comparisons, IO ordering, CLI safety, and generated
Rust in both backends. Strict Clippy, formatting, and `git diff --check` pass.
Full log: `target/operator-workspace-verified.log`. See `docs/operators.md`.

Core.Cmp follow-up: **603 tests pass across 30 workspace suites**, including 12
new comparison regressions. Core.Cmp and Prelude min/max share Ord-constrained
consuming contracts; compiled executables and separate hosted/no_std Rust
consumers verify non-Copy ownership, partial evaluation order, tie identity, float
rejection, and CLI output protection. Checked documentation preserves FnOnce
and inferred bounds. Strict Clippy, formatting, and `git diff --check` pass.
Full log: `target/core-cmp-workspace-verified.log`; see `docs/comparison.md`.

Native callback follow-up: **622 tests pass across 31 workspace suites**, including
19 new library-callback regressions. Separate hosted/no_std Rust consumers verify
Fn/FnOnce calls, forwarding, curried stages, non-static environments, associated
outputs, and ownership failures. Complete Core.Function and Core.Option library
entries compile with native callback parameters; unsupported callable layouts,
method values, and ambiguous borrow contracts fail before output creation.
Strict Clippy, formatting, and `git diff --check` pass. Full log:
`target/library-callables-workspace-verified.log`; see `docs/library-callables.md`.

Callable-environment follow-up: **712 tests pass serially across the workspace**,
including the new regression that runtime callable environments are bounded by the
named outlives regions of specialized callables (the bound is absent and rustc
rejects the generated Rust without it). Strict Clippy, formatting, `git diff --check`,
and all five `nix build` package builds pass.

### OCaml product types and tuple-backed lists

- [x] Parse `A * B * C` products (tighter than arrows), tuple expressions, and tuple patterns with precise spans.
- [x] Infer product arity/elements, borrowing, generic substitution, and correlated pattern coverage.
- [x] Lower native Rust tuples in both backends, including recursive boxed payload patterns, guards, ownership, and no_std.
- [x] Port Core.List and examples/tests from Node records to `Cons of 'a * List<'a>`.
- [x] Document syntax/contracts and validate parser, checker, compiled consumers/executables, workspace tests, and linting.

Validation: 554 tests pass across 27 workspace suites (zero failures), including
native tuple Rust consumers, no_std layouts, recursive list patterns, borrowed
temporaries, guard effects, deferred IO tuples, and inferred documentation.
Strict Clippy, workspace formatting, and `git diff --check` pass. See
docs/products.md and examples/Products.arem; full log: target/products-workspace-tests.log.

### Active goal: backend parity, generics, and recursive data

- [x] Add library matching for concrete records and algebraic types, preserving guards, borrowing, opacity, and exhaustiveness.
- [x] Emit public unconstrained generic library types/functions with explicit Rust-facing contracts and compiled Rust-consumer tests.
- [x] Support direct regular recursive data types with boxed native layouts and terminating coverage checks; add Core.List.
- [x] Document supported APIs and remaining limits; verify compiled Rust consumers, native executables, and no_std output.
- [x] Complete final workspace tests, strict Clippy, formatting, and diff checks.

Validation: 532 tests pass across 26 workspace suites, with zero failures.
`cargo clippy --workspace --all-targets -- -D warnings`, workspace formatting,
and `git diff --check` pass. Full test log: target/backend-parity-workspace-tests.log.

The three requested slices are implemented. Trait-constrained/higher-order library
exports, explicit borrowed field lifetimes, type-changing recursion,
and stack-safe traversal remain separate
work, with diagnostics rather than unsupported Rust output. Mutual recursion and
field punning are now implemented (see the records milestone below). See
docs/library-data.md.

### Concrete records in Rust libraries

- [x] Confirm public Rust record API: exported type aliases, individually public fields, nonopaque `new(...)`, no opaque constructor or automatic Clone/Copy.
- [x] Lower concrete record declarations, construction, projection, and consuming updates in library emission, including no_std + alloc.
- [x] Preserve nominal identities, field visibility, opacity, evaluation order, and reachability across module imports.
- [x] Diagnose unsupported generic/callable/borrowed field layouts without partial output; keep pattern matching deferred.
- [x] Test separate Rust consumers, ownership failures, privacy, no_std output, dead declarations, and CLI safety.
- [x] Document the Rust API and remaining limitations; validate workspace tests and linting.

Validation: 514 serial workspace tests pass, plus strict Clippy, workspace
formatting, and `git diff --check`. See docs/records.md and
examples/RecordLibrary.arem for the concrete Rust-library record API.

- [x] Reuse the `aremc` compiler library from the documentation app.
- [x] Add UTF-8 byte spans and lexical error diagnostics.
- [x] Implement and test the initial OCaml-style lexical subset.
- [x] Add and test a syntax tree and initial parser, including `IO<Unit>` annotations.
- [x] Preserve comment kinds, contents, and spans for documentation and formatting.
- [x] Implement lexer and parser for the approved initial subset.
- [x] Implement name resolution and type checking/inference.
- [x] Add lexical name resolution and let-polymorphic inference for the pure single-module subset.
- [x] Check recursive functions, annotations, constructor arities, and main's IO<Unit> type.
- [x] Add occurs-check and captured-variable generalization regression tests.
- [x] Expose `aremc --check` with inferred signatures and source-located diagnostics.
- [x] Load reachable Arem modules using exact `Module.arem` and `Module/Sub.arem` paths.
- [x] Add fixed-root imports, a CLI root override, qualified value access, and cross-module polymorphism.
- [x] Cache dependencies and diagnose missing sources, cycles, and dependency errors.
- [x] Finalize visibility/re-export syntax and module-to-Rust name mapping.
  Re-exports use a `public open` extension (values/types/constructors, cycles
  still forbidden, Arem-level only); design recorded in `docs/language.md`.
- [x] Implement `public open` re-exports with selective selectors, cycle
  diagnostics, privacy checks, and compiled-output regressions.
  Checker regressions (`tests/project.rs`), executable end-to-end
  (`tests/executable.rs`), and Rust-API boundary (`tests/codegen.rs`);
  semantics documented in `docs/language.md`.
- [x] Extend resolution and checking to imports, user-defined types, effects, and traits.
- [x] Emit Rust for one small end-to-end program.
- [x] Emit native Rust libraries for monomorphic first-order functions across source modules.
- [x] Add CLI input/output handling and nonzero failure exit codes for the implemented subset.
- [x] Test tokens, precedence, types, diagnostics, and generated Rust for the initial subset.
- [x] Compile and run generated Rust libraries and separate Rust consumers in integration tests.
- [x] Preserve lexical shadowing and diagnose unsupported lowering before creating output files.
- [x] Add first-order function reachability rooted at public entry exports, pruning dead helpers/modules.
- [x] Extend tree shaking to generic specializations, types/traits, and executable initialization.
  (No macro support needed: `foreign macro` declarations are module-local,
  never exported, and expand in place at their annotated invocations.)
- [x] Implement match expressions over algebraic variants with exhaustiveness checks.
- [x] Design a Rust macro bridge with token hygiene, typing, and explicit effect boundaries.
  Approved: std/core `foreign macro` declarations with optional `pure`,
  annotated invocations, and exactly-once argument passing; see `docs/language.md`.
- [x] Implement `foreign macro` invocations with optional purity,
  exactly-once argument bindings, annotated results, and separate Rust consumers.
  Module-local declarations, annotated invocations with strict once-bound
  arguments, `pure` + `IO` annotations rejected; executable and library
  (std/no_std) emission covered by `tests/rust_bridges.rs` and
  `tests/foreign_macros.rs`.
- [x] Defer ordinary foreign macro expansions in `IO` and authorize unsafe Rust
  at the expression site with `unsafe (...)`.
- [x] Pass string literals as Rust tokens to foreign macros without re-evaluating computed arguments.
- [x] Exercise external declarative and function-like proc macros through
  Aremgo, and lower Rust derives and type attributes in both backends.
  Runnable examples: [Rust macros](examples/rust-macros) and
  [Serde derives](examples/serde-derive).
- [x] Add module-level `test` declarations and emit isolated Rust unit tests for
  `Unit` and `IO<Unit>` bodies in both backends.
- [x] Extend native lowering to polymorphism, higher-order functions, and partial applications.
- [x] Add native typed executable specialization for nonrecursive functions, higher-order values, and concrete partial applications.
- [x] Implement strict top-level value initialization and the IO executable entry point.
- [x] Settle integer semantics, persistent-value sharing, and the public Rust module/ownership mapping.

### IO and executable programs: initial slice

Selected by the user. The initial IO instance is implemented; the revision below
replaces the original private primitives and general let-operator proposal.

- [x] Choose initial output-only actions: Core.IO.pure, bind, and print_line.
- [x] Choose left-to-right evaluation and fail-fast output errors (reusable actions superseded by consuming ownership below).
- [x] Choose --emit-rust-bin separately from existing Rust library emission.
- [x] Choose dedicated let* sugar for Monad.bind, not lexical bind lookup or general operators.
- [x] Choose Rust-style generic associated action types and initially support only the standard IO instance.
- [x] Add source-defined Monad traits/instances with a unary generic associated Action type.
- [x] Infer and generalize `let*` Monad constraints from projected input actions.
- [x] Add a first runnable example using the selected let* syntax.
- [x] Specify captured-value sharing and cross-module initializer ordering.
- [x] Implement deferred action construction and a runtime that evaluates `main`.
- [x] Test effect ordering, action reuse, strict initialization, diagnostics, and compiled executables.
- [x] Document approved semantics, examples, and remaining runtime limitations.
- [x] Add recursive executable specialization without erasing native types.
- [x] Define and enforce the value restriction for strict non-function values.

### IO architecture revision (user-requested)

The private-primitive bootstrap has been replaced. Do not give `Core.IO`
exclusive compiler privileges or treat general let operators as a goal.

- [x] Keep `unsafe_perform_io : IO<'a> -> 'a` as the explicitly unsafe runner.
- [x] Require IO to be defined in ordinary Arem source, not a privileged builtin wrapper.
- [x] Require general foreign declarations rather than an output-only special bridge.
- [x] Treat `let*` as dedicated sugar for a monad's generic bind, not a user-defined operator.
- [x] Specify ordinary wrapper type declarations, constructor access, and IO representation.
- [x] Specify foreign declaration syntax, Rust paths/types, and deferred call semantics.
- [x] Specify catchable IO exceptions and the mapping from Rust Result failures.
- [x] Specify how source-defined Monad implementations supply generic bind.
- [x] Replace private IO primitive injection with ordinary type/foreign/library facilities.
- [x] Move pure/bind/output composition into Arem source using the unsafe runner internally.
- [x] Test equivalent facilities in non-Core libraries, exception recovery, and deferred effects.
- [x] Document the source-defined replacement and explicit interoperability limits in docs/ffi.md.
- [x] Extend single-constructor wrappers to algebraic variants and exhaustive matching.
- [x] Extend foreign declarations to borrowing, methods, and generic layouts: `&T`/`&'a T` borrows in foreign signatures, Rust method paths as foreign targets, and optional generic headers (`foreign name<lifetime 'a, 'b> : ...`) whose names must exactly match the signature's free variables. A missing header keeps the v0.1 implicit-generalization behavior; trait/outlives bounds in foreign headers are rejected (rustc validates the actual Rust signature); `pure foreign` cannot have generic parameters. Library codegen splits lifetime/type parameters (lifetimes first). Tests: `executable.rs` `foreign_generic_headers_allow_lifetimes_and_type_parameters` and `foreign_generic_headers_reject_unresolved_or_bounded_parameters`, `codegen.rs` `generic_foreign_libraries_split_lifetime_and_type_parameters`, aremdoc declaration tests. Documented in docs/ffi.md.
- [x] Resolve declared Rust dependencies for foreign targets through `aremgo` and Cargo (section 5).

### Direct implementations, implicit Prelude, and explicit exports

- [x] Replace the IO marker with `impl Monad for IO`, targeting the declared wrapper directly.
- [x] Choose a file-wide, leading `unopen Core.Prelude` opt-out.
- [x] Require explicit pub for let, type, trait, and foreign declarations.
- [x] Export constructors with pub types unless opaque; reject public interfaces exposing private types.
- [x] Open the existing Core.Prelude implicitly, with ordinary explicit Core opt-outs to avoid cycles.
- [x] Enforce private-by-default imports and public Rust-library export roots.
- [x] Migrate Core, examples, documentation, and tests to explicit public APIs.
- [x] Test direct Monad targets, Prelude defaults/opt-outs, privacy, and compiled outputs.

### Source modularization

- [x] Split the four largest `aremc` source files into submodules following the
  existing `use super::*` + sibling `impl` block convention (no semantic changes):
  - `codegen.rs` 1920 → 1077 lines; methods moved to `codegen/types.rs`,
    `codegen/functions.rs`, `codegen/expressions.rs`, `codegen/definitions.rs`.
  - `parser.rs` 1913 → ~460 lines; methods moved to `parser/items.rs`,
    `parser/types.rs`, `parser/expressions.rs`, `parser/patterns.rs`;
    tests moved to `parser/tests.rs`.
  - `infer.rs` 1794 → ~675 lines; methods moved to `infer/module.rs`,
    `infer/bindings.rs`, `infer/expressions.rs`; tests moved to `infer/tests.rs`.
  - `executable.rs` 1464 → ~260 lines; methods moved to `executable/types.rs`,
    `executable/bindings.rs`, `executable/expressions.rs`; free helpers moved
    to `executable/helpers.rs`.
  - `lexer.rs` 741 → ~500 lines; tests moved to `lexer/tests.rs`.
- [x] Keep the workspace buildable between files; `cargo fmt`,
  `cargo check --workspace --all-targets`, `cargo clippy --workspace --all-targets`,
  and `cargo test --workspace` all pass.
- [x] Split the three largest `aremc` integration test files into thematic
  submodules (no semantic changes; parent files keep the preamble, shared
  fixtures, and `mod` declarations only; submodules use `//! Name.` +
  `use super::*;`, matching the existing `tests/support/mod.rs` convention):
  - `tests/codegen.rs` 2158 → 126 lines; test groups moved to
    `tests/consumer/mod.rs`, `tests/initialization/mod.rs`,
    `tests/instance/mod.rs`, `tests/io/mod.rs`, `tests/purity/mod.rs`,
    `tests/tree_shaking/mod.rs`.
  - `tests/library_records.rs` 1443 → 120 lines; groups moved to
    `tests/algebraic_types/mod.rs`, `tests/fields/mod.rs`,
    `tests/layout/mod.rs`, `tests/lifetimes/mod.rs`,
    `tests/product/mod.rs` (renamed from `algebraic`/`products` to avoid
    colliding with the existing `tests/algebraic.rs` and `tests/products.rs`
    integration test crates).
  - `tests/project.rs` 1301 → 97 lines; groups moved to
    `tests/core/mod.rs`, `tests/imports/mod.rs`,
    `tests/resolution/mod.rs`, `tests/visibility/mod.rs`.
- [ ] Optional follow-up: decompose the `codegen::emit_library` worklist
  function (~695 lines) into phased helpers. Requires extracting its shared
  mutable state into a context struct; riskier than the method moves above.

## 3. Standard library (`Core`)

### Bundled library APIs

- [x] Add lazy recovery and conversion helpers to Core.Option and Core.Result.
- [x] Implement `Monad` for Core.Option and Core.Result, preserving the error type across Result binds.
- [x] Add deferred byte buffers and scalar draws in `Std.Random` using the vendored `rand` crate.
- [x] Add consuming list traversal and portable UTF-8 buffer conversion to Alloc.
- [x] Add allocation-free `Core.Char` conversions, UTF-8 encoding, and Unicode classification.
- [x] Add pure, consuming `Alloc.List.append` for joining two lists in order.
- [x] Add consuming `Alloc.List.take` and `drop` for selecting prefixes and suffixes.
- [x] Add boolean and borrowed equality assertions to Test.
- [x] Add and vendor the first Std bridges for filesystem, environment, printing,
  time, regex, Base64, JSON, TOML, CBOR, zlib, PNG/JPEG, BLAKE3, and Ed25519 verification.
- [x] Supply Serde derives through Std and add typed Postcard, JSON, TOML, and CBOR codecs.
- [x] Run native IO continuations inside the scopes of their borrowed locals in both backends.
- [x] Add deferred `Core.IO.map`, native buffer constructors in `Alloc.Vec`,
  and payload assertions in `Test`.
- [x] Bridge all six SHA-2 digest variants and Ed25519 signing and raw signature
  export through already-vendored crates.
- [x] Add hosted and Tokio standard-stream handles, `Read`/`Write` bounds, and byte IO.
- [x] Add boxed `Reader` and `Writer` handles for synchronous and Tokio byte IO.
- [x] Expose `std::io::Error::other` as the pure `Std.IO.other` constructor.
- [x] Accept `foreign pure` functions with concrete native signatures, including borrowed vectors, without an IO action.
- [x] Add `Std.IO.read_exact` and `Std.IO.write_all` for fixed-size reads and complete writes.
- [x] Read UTF-8 lines with `Std.IO.read_line`, preserving the reader and distinguishing EOF from empty lines.
- [x] Sequence nested IO, Result, and Option with multi-star binds.
- [x] Add synchronous and Tokio `file_exists` checks that preserve IO errors.
- [x] Add and vendor the Std TAR/ZIP, Tokio/HTTP, tracing, X25519, ML-KEM-768,
  Argon2id, and AEAD bridges. Validate the package tests, generated Rust libraries,
  and an offline consumer using HTTP and async filesystem IO.
- [x] Add XChaCha20-Poly1305 packed and detached operations and 32-byte
  Argon2id raw hashing with a caller-provided salt.

### Callable signature cleanup and function combinators

- [x] Audit nested FnOnce annotations in .arem files; change Callables.run to an outer arrow while retaining required consuming IO/Monad, operator, ordering, and foreign-call stages.
- [x] Verify the rewritten reusable callback runner still accepts consuming callbacks.
- [x] Add ordinary source-defined Core.Function combinators with explicit reusable versus consuming stages; keep Function out of Prelude and preserve the user's IO import.
- [x] Test polymorphic partials, owned captures, effect order, imports, ownership failures, and bundled documentation.
- [x] Add examples and document callable contracts; validate the workspace.

### IO dependency tolerance in Rust-library emission

- [x] Preserve the user's new Core.IO import in Core.Prelude; do not implicitly re-export IO names.
- [x] Allow unused declarations in dependency modules while retaining unsupported entry-module API diagnostics.
- [x] Preserve unsupported constructor/foreign value identities and lexical shadowing until reachability diagnoses actual uses.
- [x] Keep every strict top-level initializer and foreign implementation-evidence check from being silently pruned.
- [x] Test default-Prelude libraries, mixed modules, source locations, shadowing, initializer errors, and CLI output protection.

### Portable Core and hosted Std

- [x] Keep portable Core.IO and allow alloc; move std-dependent output/errors into Std.IO while preserving the Prelude's Core.IO import.
- [x] Bundle/reserve Std modules, prohibit Core-to-Std imports and hosted Rust paths, and add Std documentation selection.
- [x] Separate portable exception/callable runtime definitions from hosted console/process support.
- [x] Add no_std Rust-library emission for the implemented first-order subset, with alloc only for live String types/literals.
- [x] Reject Std imports and std Rust mappings in no_std mode; preserve existing unsupported library-ABI diagnostics.
- [x] Migrate hosted examples/tests/docs, update Prelude dependency expectations, and validate compiled no_std libraries plus the full workspace.

Validation: 498 workspace tests pass, including compiled no_std rlibs, separate
Rust consumers, and the portable boxed-callable/exception runtime with alloc.
Higher-order/IO Rust-library ABI support remains future work; this milestone
does not enable no_std executable emission.

### Selective imports and Rust-style implementation headers

- [x] Define selective open/unopen scope rules and confirm the ADT scope (wrappers now; ADTs deferred).
- [x] Parse named/constructor selectors and Rust-style impl generic targets.
- [x] Resolve selective imports/removals without conflating types and constructors.
- [x] Update lowering, Core sources, examples, and language documentation.
- [x] Add parser, visibility, implementation, and compiled-output regression tests.
- [x] Run workspace tests, formatting checks, and linting (210 tests and Clippy pass;
  workspace rustfmt reports pre-existing formatting differences).

- [x] Bundle registered Arem sources under the reserved `Core` import namespace.
- [x] Use PascalCase source paths and child modules: Core.Bool, Core.Cmp, Core.Num, Core.Prelude.
- [x] Add pure boolean, integer comparison, and numeric helper modules.
- [x] Replace the provisional single Int model with U64/U32/U16/U8, I64/I32/I16/I8, and F64/F32.
- [x] Parse/check Rust-style numeric suffixes (for example, 1u64, 1i32, 1.0f64, and 1.0f32), including range diagnostics.
- [x] Choose contextual literals with module-boundary I32/F64 defaults, native IEEE floats, no implicit promotions, and removal of Int (the original checked-integer policy is superseded by the Rust-profile migration below).
- [x] Design explicit numeric conversions and native numeric trait APIs.
- [x] Make standard-library math/comparison functions generic using interoperable Rust traits and appropriate bounds.
- [x] Test numeric widths, signedness, suffixes, float literals, and generated Rust interoperability.
- [x] Test generic numeric trait constraints after trait-generic math is implemented.
- [x] Add a default Prelude with a leading, file-wide unopen Core.Prelude opt-out.
- [x] Share builtin type arities/native mappings between checking and lowering.
- [x] Check and emit Core through the normal compiler pipeline.
- [x] Test relocated compiler binaries, namespace isolation, boundary values, and strict calls.
- [x] Generate bundled-module documentation with `aremdoc --core MODULE`.
- [ ] Add trait-based Clone/Copy/Eq/Ord, operators, and conversions.
- [x] Add Option/Result with algebraic types and pattern matching.
- [ ] Add generic iterators, strings/collections, and formatting.
- [x] Add hosted `Std.Concurrent` with deferred MVar operations, a worker count
  from `available_parallelism`, and `forkOS` on dedicated Rust threads.
- [x] Add `Std.Async.forkIO` for Tokio's blocking pool and `forkAsync` for
  sendable futures on the async executor.
- [x] Return unstarted futures from async file, HTTP and timer operations;
  let callers choose direct execution with `block_on` or explicit spawning.
- [x] Store concrete future operations inline and drive them without boxing.
- [x] Add `IOVar`, bounded and rendezvous channels, and counting and FIFO
  semaphores (`Sem`, `QSem`, `QNSem`).
- [x] Add [runnable concurrency examples](examples/concurrency), including
  Arem future construction and a custom future through Rust FFI.
- [x] Add `let async`, `async (...)`, and `await (...)` with inline hosted
  futures, and distinguish unit patterns from wildcards in `let*`.
- [x] Define the async Std operations in Arem and await native I/O through
  module-local `foreign async` declarations.
- [x] Lower text literals as Rust `&'static str`, provide explicit owned
  conversion and concatenation in `Alloc.String`, and collect `Std.Env.argv`
  in one pass.
- [x] Rename `Alloc.Bytes` to `Alloc.Vec`, add owned `Vec`/`List` conversion
  (`to_list`, `from_list`) and `String.chars` character decoding, and extend
  the portable foreign allowlist for the new vector primitives.
- [x] Return values directly from pure Alloc and Std operations, keeping
  file access, clocks, randomness, and shared-state operations in `IO`.
- [x] Make `String.from` trait-based and provide a consuming `List<Char>` conversion.
- [x] Add ordinary Core.IO wrappers, generic bind, typed catch, and Rust-backed output without exclusive primitives.
- [ ] Settle automatic prelude contents and long-term module/API compatibility.

## 4. Native trait system

### Generic numeric traits: approved direction and staged implementation

#### Primitive Rust-profile overflow migration

- [x] Share native Rust arithmetic trait-call lowering between both backends.
- [x] Preserve runtime evaluation of literal-only arithmetic without Rust constant-overflow lint failures.
- [x] Test enabled/disabled overflow checks, all integer widths, signed negation,
  division traps, strict evaluation, and unchanged IEEE floating behavior.
- [x] Update Core/documentation and add examples/Overflow.arem; 286 workspace tests
  pass with `--test-threads=1`, and strict Clippy passes. Workspace rustfmt still
  reports pre-existing differences in infer/declarations.rs and project.rs.

#### Trait pipeline

### Executable traits, pure Rust bridges, and native ownership revision

- [x] Specialize generic trait calls and associated projections using checked implementation identities.
- [x] Preserve definition-site captures, higher-order uses, and recursive specialization.
- [x] Add explicit trait parameters to declarations, bounds, implementations, and projections.
- [x] Add `pure foreign trait`, explicit `foreign impl`, and optional Rust method renames.
- [x] Support std/core paths, shared reference inputs, and owned results; omit external dependencies.
- [x] Replace automatic owned-value sharing with native Rust moves/references; delegate borrowing to rustc.
- [x] Add `FnOnce<'a, 'b>` and `fun once`; keep ordinary arrows/Fn reusable.
- [x] Migrate IO to consuming actions/thunks/continuations and revise sharing tests.
- [x] Add bridge/ownership/generic-dispatch integration tests and document limitations.
- [x] Validate 346 serial workspace tests, 14 bridge regressions, strict Clippy,
  and `git diff --check`; workspace rustfmt still reports only pre-existing
  `bin/aremc/src/project.rs` differences.
- [x] Improve callable inference, explicit lifetime relationships, and controlled projection-normalization diagnostics.

#### Contextual callable inference

- [x] Use binding annotations and trait signatures before checking function bodies.
- [x] Propagate known callable argument/result types through applications, lambdas, local lets, conditionals, and matches.
- [x] Preserve the Fn/FnOnce distinction, generic contracts, and rustc ownership validation.
- [x] Add checking, compiled-execution, imports, and failure regressions; update documentation and validate.
- [x] Add examples/Callables.arem; validate 368 serial workspace tests, strict
  Clippy, and `git diff --check`. Workspace rustfmt still reports only pre-existing
  `bin/aremc/src/project.rs` differences.

#### Associated-type normalization hardening

- [x] Bound associated-alias expansion and report excessive chains at the implementation span.
- [x] Distinguish cyclic executable projections from excessive expansion without penalizing ordinary nested types.
- [x] Add checker, CLI, and normalization regressions; document limits and validate the workspace.
- [x] Validate 353 serial workspace tests, strict Clippy, and `git diff --check`;
  workspace rustfmt still reports only pre-existing `bin/aremc/src/project.rs` differences.

- [x] Infer ordinary trait predicates through let generalization and source imports.
- [x] Check complete explicit bounds universally, without adding hidden bounds.
- [x] Support qualified associated projections such as Combine.Output<'a>.
- [x] Display constrained signatures and diagnose ambiguity, private bounds, and
  unsupported generic executable dispatch without panics or partial output.
- [x] Add checker/CLI regressions and preserve concrete dispatch and Monad behavior.
- [x] Add examples/Constrained.arem and document checker-only generic dispatch;
  331 workspace tests pass with `--test-threads=1`, strict Clippy passes, and
  workspace rustfmt reports only pre-existing project.rs differences.
- [x] Extend executable specialization to inferred method predicates and projections.

- [x] Implement approved ordinary static traits: Self, multiple associated types,
  trait-qualified concrete dispatch, and in-scope (not local-only) implementations.
- [x] Preserve Monad/legacy unary-family checking; reject duplicate implementations across loaded modules.
- [x] Test checking, privacy/import scopes, associated-type substitution, compiled
  executable dispatch, and explicit diagnostics for unresolved generic dispatch.
- [x] Document the concrete slice in docs/traits.md and examples/Traits.arem;
  all 308 workspace tests pass with `--test-threads=1`, strict Clippy passes,
  and only pre-existing project.rs formatting differences remain.

- [x] Select ordering and arithmetic together, inline Rust-style bounds, and inferred constraints.
- [x] Choose Core arithmetic traits that bridge Rust operator traits, not a separate checked hierarchy.
- [x] Choose Rust-profile overflow behavior as the target, replacing checked integer arithmetic.
- [x] Choose explicit Zero/One/signed capabilities and Rust-compatible floating abs/signum behavior.
- [x] Record the design, migration impact, and remaining interoperability decisions in docs/numeric-traits.md.
- [x] Parse explicit binding type parameters and qualified, multiple trait bounds with spans.
- [x] Replace syntax-only header rejection with checked explicit trait bounds.
- [x] Test header parsing, byte spans, malformed/duplicate bounds, documentation escaping,
  and CLI failure without output; workspace tests (280) and strict Clippy pass.
- [x] Generalize trait declarations/implementations beyond the Monad-specific representation.
- [x] Resolve and infer ordinary trait predicates; preserve them through let generalization and imports.
- [x] Implement ordinary Core-to-Rust trait bridges and coherence/effect checks.
- [x] Migrate primitive integer overflow behavior to Rust's overflow-check configuration.
- [x] Lower constrained functions in both native backends.
- [x] Migrate Core.Cmp and Core.Num with Ord/Signed capabilities and float edge-case tests.
- [x] Test generic inference, invalid bounds, Rust consumers, overflow profiles, and compiled programs.

- [x] Agree on ordinary static trait/implementation syntax and the concrete supported subset.
- [x] Implement the approved unary associated-type/static-method subset and source-defined Monad dispatch.
- [x] Represent native and imported traits in name resolution and type checking.
- [x] Implement bounds, method resolution, and coherence checks.
- [x] Lower native trait declarations/implementations to Rust traits.
- [x] Test generic trait-constrained functions and Rust trait interoperability.

## 5. Project tooling (`aremgo`)

### Executable project workflow

- [x] Define `Aremgo.toml`, `Aremgo.lock`, and the `src/Main.arem` executable layout.
- [x] Scaffold new projects without overwriting an existing path; discover and validate the nearest manifest from subdirectories.
- [x] Resolve and pin transitive Arem Git dependencies with package-local import aliases; forward declared Rust dependencies to Cargo.
- [x] Add `check`, `build`, and `run` with propagated failure status and isolate generated artifacts under `target/aremgo`.
- [x] Test scaffolding, malformed manifests, subprocess failures, real build/run workflows, and lockfile reuse after an upstream branch moves.
- [x] Document the manifest, dependency rules, and commands in [README.md](README.md#executable-programs).
- [x] Run Arem unit tests and discovered `tests/*.arem` integration targets
  with `aremgo test`, including test filters and failure status.
- [x] Build Core, Alloc, Std, and Test as separate Aremgo library projects, auto-bundle
  their modules, and forward bundled Std's Rust dependencies to consumers.
- [x] Vendor resolved registry and Rust Git dependencies, including Std's, for
  offline Cargo builds.
- [x] Ship Std's locked Rust vendor snapshot with installed tools and verify
  offline use from an empty Cargo cache.
- [x] Select Cargo dependencies from emitted Rust for executables, tests, and
  editor checks; keep Std's full distribution lock separate from target builds.
- [x] Support Arem workspace members, package selection, local package imports,
  and shared build state with per-member Cargo resolution.
- [x] Pass through `[cargo]` manifest tables, including dependencies and native executable targets, with paths resolved from the declaring package.

## 6. Formatter (`aremfmt`)

- [x] Define the initial two-space, line-preserving formatting style.
- [x] Format with the compiler lexer and parser while preserving comments and literals.
- [x] Provide stdout/stdin, `--write`, and `--check` modes.
- [x] Test comment-preserving output, invalid input, and idempotent formatting
  with unchanged tokens across the examples.
- [x] Derive indentation from compiler syntax and reuse the formatter in editors.
- [x] Normalize comparison and generic spacing and add unified diff previews.

## 7. Language server (`aremlsp`)

- [x] Implement stdio LSP initialization, shutdown, and incremental buffer synchronization.
- [x] Publish compiler diagnostics using UTF-16 editor ranges and unsaved buffers.
- [x] Add inferred-type hover and go-to-definition using compiler-resolved declarations and Aremgo import scopes.
- [x] Test protocol exchanges, import resolution, shadowing, and unsaved edits.
- [x] Complete in-scope names, qualified members, types, and record fields in unsaved buffers.
- [x] Complete import paths and suggest public functions and values with selective auto-imports.
- [x] Show generated function documentation in hover and completion using the HTML generator's comment attachment rules.
- [x] Publish Rust type and borrow errors for unsaved Arem, using Aremgo's cached Git and Rust dependency resolution.
- [x] Map Rust borrow errors and related locations to Arem expressions in the editor and in `aremc --check-rust`.
- [x] Name Arem values in borrow errors, pinpoint moves out of reusable closures, and share the diagnostics with Aremgo entry builds.
- [x] Add document formatting, declaration outlines, folding, and resolved-name highlights.
- [x] Complete import selectors, constructors, and trait bounds; navigate to imported modules.
- [x] Add import and module-name quick fixes, and sort selectors without reordering opens.
- [x] Preview module exports in import hover and completion, navigate from selectors to their declarations, and open embedded library sources in editors.

### Tree-sitter

- [x] Build the standalone `tree-sitter-arem` grammar and highlighting queries.
- [x] Test the grammar corpus and parse the bundled Arem sources and examples in CI.
- [x] Test highlight captures for declarations, types, calls, parameters, and string escapes.
- [x] Highlight nested pattern roles, character escapes, lifetimes, and effect syntax.

## 8. Documentation generator (`aremdoc`)

### Declaration documentation

- [x] Render records, algebraic/foreign types, traits, implementations, and foreign functions alongside lets.
- [x] Preserve binding anchors and add unique declaration/member navigation anchors.
- [x] Attach leading docs to declarations and visible members without leaking hidden representation comments or implementation bodies.
- [x] Respect opacity: hide opaque constructors/private record fields while documenting all nonopaque construction fields.
- [x] Include checked foreign and implementation-method signatures where available.
- [x] Fix foreign impl source spans to include the prefix, and recover exact trait-method Rust mappings even with adjacent generic closers or duplicate names in syntax-only docs.
- [x] Add examples/Documentation.arem and docs/documentation.md; test escaping, member ordering, shadowing, Core modules, CLI failures, and source spans.
- [x] Validate 463 serial workspace tests, strict Clippy, workspace rustfmt, and `git diff --check`.

### Checked signature documentation

- [x] Add opt-in `--infer` and file-based `--source-root` using the normal project checker.
- [x] Check bundled Core entries with canonical module identities, without filesystem source lookup.
- [x] Render inferred types and trait predicates by binding span, preserving explicit source signatures and existing anchors.
- [x] List source argument names and patterns alongside inferred types for functions and implementation methods.
- [x] Test imports, shadowing, escaping, deferred effects, and failure-before-output; update docs and validate.
- [x] Validate 380 serial workspace tests, strict Clippy, workspace rustfmt, and
  `git diff --check`. Formatting the touched project.rs also resolves the previously
  recorded workspace rustfmt differences.

- [x] Add the fifth binary crate to Cargo and Nix package configuration.
- [x] Generate HTML for top-level bindings and explicit signatures in one module.
- [x] Extract leading OCaml-style documentation comments using the compiler lexer.
- [x] Escape HTML and provide binding navigation anchors.
- [x] Add CLI help, version, input/output handling, and failure exit codes.
- [x] Test comment attachment, escaping, regeneration, diagnostics, and CLI failures.
- [x] Render Markdown, highlight fenced Arem examples, and resolve local documentation links.
- [ ] Add project/module discovery and multi-module output.
- [x] Include inferred signatures once type inference is available (`--infer`).
- [x] Document types, native traits, implementations, and foreign interfaces, including visible member documentation.
- [ ] Implement documentation tests and integrate with `aremgo`.

## 9. Expand and harden

### Currying and broader higher-order polymorphism

- [x] Inspect existing curried declarations, partial application, specialization, and FnOnce support.
- [x] Keep curried arrow syntax and nested binary FnOnce types; prioritize let-polymorphic bindings, aliases, returned functions, and partial applications.
- [x] Keep explicit fun/Fn versus fun once/FnOnce ownership without hidden clones, callable-kind polymorphism, or higher-rank parameters.
- [x] Reuse checked let-polymorphism and universal contracts without adding implicit owned-value cloning or changing callable kinds.
- [x] Stage eligible callable aliases, returned functions, and generic partial applications while evaluating strict prefixes and arguments once.
- [x] Preserve consuming binding ownership across type instantiations, aliases, and higher-order passing with native non-Copy witnesses.
- [x] Extend native executable specialization, including trait/constructor aliases and recursive partial applications over remaining declared parameters.
- [x] Test multiple arguments, partial applications, imports, generic instantiation, captures, deferred IO, and callable ownership failures.
- [x] Add examples/HigherOrder.arem and docs/higher-order.md; document concrete-annotation fallbacks for unsupported polymorphic initializers.
- [x] Validate 442 serial workspace tests (31 new higher-order regressions), strict Clippy, workspace rustfmt, and `git diff --check`.
- [x] Extend staging to runtime-selected polymorphic callables: binding-site
  monomorphization gives a selected binding one concrete callable type shared
  by all uses, with Fn/FnOnce split, if/match selection, argument passing,
  record/ADT field storage, and local selection parity. Dead unconstrained
  selections fail type checking with a concrete-type diagnostic instead of a
  codegen staging error. Documented in docs/higher-order.md and docs/language.md;
  regressions in higher_order.rs and library_callables.rs.

### OCaml-style records

- [x] Confirm declaration syntax: `type Record<'a> = { name: String; data: 'a };`.
- [x] Confirm OCaml-style construction/access, nominal inference with ambiguity diagnostics, consuming updates, and destructuring.
- [x] Make fields private by default with per-field pub; allow nonopaque construction/updates of all fields and opaque public-field access/patterns.
- [x] Allow public records to contain private named types without exporting those names.
- [x] Parse named record declarations, fields, and approved record expressions with byte spans.
- [x] Check generic fields, nominal record identities, imports/opacity, and missing/duplicate/unknown fields.
- [x] Lower records to native Rust structs in executables with source-order field evaluation and explicit moves/borrows.
- [x] Add checker, parser, compiled-executable, ownership, and diagnostic regressions.
- [x] Generalize match coverage to product patterns, preserving cross-field correlations and guard rules; exhaustively test boolean record coverage.
- [x] Document supported syntax in docs/records.md and add examples/Records.arem.
- [x] Validate 411 serial workspace tests, strict Clippy, workspace rustfmt, and `git diff --check`.
- [x] Extend concrete record support to the public Rust-library source API with approved constructor/field visibility.
- [x] Extend library records to generics/matching and direct regular recursive layouts.
- [x] Support nested boxed-edge patterns through borrow-first tests and selected-arm extraction (product-type milestone).
- [x] Implement mutual recursion (`let rec a ... and b ...`) and field punning; keep type-changing recursion and type-changing record updates rejected with clear diagnostics.

  Decisions:
  - `rec` applies to the whole `and` chain; a chain without `rec` is a clear
    diagnostic, as are duplicate member names. `pub` applies to the whole
    binding group. Trait-impl methods are single bindings and cannot be
    `and`-joined.
  - AST: `Item::Let(Vec<Binding>)` (group span = first start .. last end);
    local `ExprKind::Let { bindings, body }`. Inference treats non-recursive
    groups as independent classic bindings (own name not in scope) and
    recursive groups as one shared local environment where each member is
    monomorphic.
  - Both backends lower mutual groups to sibling functions sharing one
    definition-site capture set; the executable backend requires concrete
    (annotated) mutual members, while a single `let rec` keeps lazy
    specialization. The library backend keeps rejecting local (expression)
    recursion.
  - Field punning `{ name }` desugars to `{ name = name }` in literals and
    updates; the record type is still selected by annotation/context.
  - Note: `parser/expressions.rs` is an orphan module (not in the parse tree);
    the live parser is `parser.rs`. Wiring it in is a separate follow-up.

  Validation: 59 executable, 86 lib, and library-backend regression suites pass;
  strict Clippy, workspace rustfmt, and `git diff --check` green. See
  docs/records.md (punning), docs/language.md (recursion), and
  docs/higher-order.md (mutual/type-changing decisions).

### Concrete numeric types and literals

- [x] Confirm unsuffixed literal inference/defaults, Int migration, and initial arithmetic semantics.
- [x] Add fixed-width integer/float primitives and Rust-style suffixes with range diagnostics.
- [x] Type-check numeric expressions/patterns without implicit cross-type promotion.
- [x] Extend both Rust backends and executable specialization to native numeric types.
- [x] Migrate Core/examples as agreed; keep trait-generic math explicitly tracked separately.
- [x] Test boundaries, mismatches, floating-point behavior, diagnostics, and compiled Rust interoperability.
- [x] Update documentation and run workspace validation (271 tests and strict
  Clippy pass; remaining workspace rustfmt differences predate this milestone).

### Richer match patterns

- [x] Confirm nested-pattern, literal-pattern, and guard syntax/coverage rules.
- [x] Parse nested constructor patterns, literals, and optional guards with source spans.
- [x] Infer nested bindings and boolean guards while preserving arm-local scopes.
- [x] Check structural exhaustiveness and unreachable arms; guarded arms do not establish coverage.
- [x] Emit native typed Rust matches without repeated scrutinee evaluation.
- [x] Test nested coverage, opacity/imports, recursive captures, guard effects, and compiled programs.
- [x] Document the supported pattern subset and run workspace validation (258 tests
  and strict Clippy pass; pre-existing workspace formatting differences remain).

### Typed executable recursion

- [x] Specialize recursive functions to concrete native closure factories.
- [x] Thread immutable definition-site captures without runtime reference cycles.
- [x] Support local/imported recursion, currying, higher-order uses, and function literals.
- [x] Deduplicate identical recursive specializations and preserve source-order initialization.
- [x] Add compiled regression tests for recursion, captures, IO, shadowing, and diagnostics.
- [x] Document remaining stack/specialization limits and run workspace validation
  (244 tests and strict Clippy pass; existing workspace formatting differences remain).
- [x] Skip callable allocation at statically known unary recursive calls in
  executables, including mutual recursion; verify with a counting allocator.
- [x] Remove staging allocations at statically known, fully saturated curried
  recursive calls; verify allocation counts, argument order, and partial reuse.
- [x] Lower eligible unary self-tail calls with scalar or tuple state to
  constant-stack loops; verify deep recursion with a small stack and allocation counter.
- [x] Lower eligible unary mutual tail calls to a shared state machine; verify
  deep transitions between different argument types on a small stack with no
  heap allocations.
- [x] Lower eligible fully applied curried self-tail calls to tuple-state
  loops; verify bounded stack, zero allocations, and argument evaluation order.
- [ ] Extend mutual tail-call lowering to eligible curried groups.
- [x] Store concrete local partial applications inline when all uses directly
  supply the remaining arguments; verify allocation counts, argument order, and reuse.
- [x] Pass known unary callbacks as concrete Rust closures at eligible
  higher-order calls; verify zero allocations, invocation order, and reuse.
- [x] Keep callbacks inline through statically known forwarding chains;
  verify no boxing or allocations and preserve move semantics.
- [x] Keep hosted `Core.IO` bind continuations inline and run immediately
  consumed binds without boxing an intermediate action.
- [x] Keep known non-escaping `Core.Function` compositions inline; verify
  zero allocations, no boxed stages, and inner-before-outer execution.
- [x] Store concrete local IO thunks inline for known consumers; verify
  zero allocations, deferred execution, and effect order.
- [x] Use function pointers for eligible captureless local callable storage and
  known returns; verify runtime selection, reuse, and zero allocations.

### Algebraic types and exhaustive matching

- [x] Confirm variant declaration syntax and the initial pattern subset with the user.
- [x] Extend wrapper declarations to multiple nullary/single-payload constructors.
- [x] Generalize match expressions to multiple arms, with exhaustive coverage and unreachable-arm diagnostics.
- [x] Preserve separate type/constructor selection for open and unopen.
- [x] Lower algebraic values and matches to native typed Rust executable code.
- [x] Add Core.Option and Core.Result with initial pure helpers.
- [x] Add parser, inference, privacy, selective-import, and compiled-execution tests.
- [x] Update documentation and verify workspace tests and linting (228 tests and
  strict Clippy pass; workspace formatting still has pre-existing differences).
- [x] Extend patterns to nesting, guards, and literals.
- [x] Design recursive algebraic types and alternative/alias patterns. Recursive
  algebraic types ship (Core.List); alternatives and `as` aliases are approved in
  `docs/language.md`.
- [x] Implement alternative (`p | q`) and alias (`x as p`) patterns in match
  arms, function parameters, `fun` expressions, and `let*` bindings, with
  same-bindings rules, per-pattern exhaustiveness, cross-parameter duplicate
  rejection, guards, and compiled-execution regressions (executable and
  library backends).
- [x] Extend alternative/alias patterns to destructuring local value bindings
  such as `let x as (a, b) = e in body`, with regressions.

- [ ] Add agreed language features incrementally, with regression tests.
- [x] Exercise Rust interoperability and effect-safety boundaries.
- [x] Add CI for formatting, linting, and workspace tests.
- [x] Fix intermittent Linux ETXTBSY in the parallel relocated-compiler CLI
  test. The test copied the binary with `fs::copy`, which held a writable
  descriptor in the test process; a child spawned concurrently by another
  test thread inherited it, and Linux refuses to exec a file that is open
  for writing elsewhere (ETXTBSY). The test now relocates the binary with a
  hard link, which adds a second name without ever opening the file for
  writing, so the race is impossible by construction. The suite now passes
  with the default parallel `cargo test --workspace` (CI no longer needs
  `--test-threads=1`).
- [x] Document examples, limitations, installation, and releases. README has
  Installation, Releases, and Limitations (v0.1) sections; CHANGELOG.md carries
  the v0.1.0 entry; representative programs live in `examples/`.
