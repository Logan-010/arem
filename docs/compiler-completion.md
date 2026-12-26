# Compiler completion gate

The active objective is to finish `aremc` before expanding the project manager,
formatter, language server, or documentation app. This is not a claim that all
checker-supported programs already transpile.

## Delivered in this pass

- Preserved and validated the product-type/tuple-backed-list work.
- Added ordinary static native Rust traits and implementations, constrained
  library functions, associated outputs, and pure Rust-trait bridges.
- Kept foreign implementation evidence live and checked by rustc, even when no
   exported function calls it. Added native foreign type aliases, including
   positional generic mappings and explicit lifetime parameters for Rust aliases.
- Added fully applied contiguous returned function literals, preserving explicit
  Fn/FnOnce capture contracts instead of introducing hidden cloning.
- Added separate Rust-consumer, no_std, ownership-failure, evidence-failure,
  recursion, source-import, and CLI no-partial-output regressions.
- Added `.github/workflows/compiler.yml` for locked workspace tests, generated
  Rust consumers, strict Clippy, formatting, and whitespace checks. The workflow
  has not been run on GitHub from this session; its commands are validated locally.
- Added [generic operator predicate inference](operators.md), retaining native
  associated outputs, source evidence, literal defaults, and explicit ownership.
- Generalized [Core.Cmp and Prelude min/max](comparison.md) through the existing
  Ord bridge, retaining consuming partials and native non-Copy Rust contracts.
- Added [native Rust callback parameters](library-callables.md), direct/curried
  calls, forwarding, and unary function items without boxing or static lifetimes.
- Lowered [generic associated types](library-traits.md#generic-associated-types-and-monad)
  to Rust, including the bundled Monad API and library `let*` for concrete instances.
- Added explicit Monad-bounded library exports that call `Monad.pure`, verified
  with separate Rust consumers.
- Specialized Arem calls to Monad-bounded helpers using explicit concrete
  `Monad.Action` annotations, including hosted IO and source action families.
- Added generic `let*` under explicit Monad bounds, with native `FnOnce`
  continuations in Rust libraries and specialization in hosted executables.
- Inferred `let*` Monad bounds when the input action identifies a generic
  family, with diagnostics for unknown or incompatible families.
- Added allocation-free runtime selection of deferred IO actions in Rust
  libraries, with native Result values verified by a separate consumer.
- Added allocation-free runtime selection of one- and two-stage library callables,
  preserving native `Fn` and `FnOnce` contracts.
- Added statically known two-stage library callable returns, with stage order
  and consuming ownership verified by separate Rust consumers.
- Added boxed single-stage record fields, verifying repeatable `Fn` calls and
  consuming `FnOnce` moves across the Rust-library boundary.
- Added owned deferred IO fields in records; separate Rust consumers verify
  deferred execution, native Result, and consuming field ownership.
- Added direct owned IO parameters with native generic thunks, verified with
  a separate Rust consumer.
- Added named lifetimes for borrowed record fields in the Rust library backend;
  separate Rust consumers verify both valid borrows and rejected escapes.
- Added named environment lifetimes for stored `Fn` and `FnOnce` fields,
  including independent borrowed captures and rejected escapes.
- Added borrowed records with explicit lifetimes in generated executables,
  verifying independent borrows and rustc diagnostics for escapes.
- Added explicit scalar library initialization, with source-ordered, per-instance
  effects verified by a separate Rust consumer.
- Added instance methods for exports that read initialized scalar state
  directly or through other Arem functions.
- Added owned `String` slots with shared accessors and captures. A separate
  Rust consumer verifies that each instance retains the initializer's buffer.
- Added concrete owned record slots, with shared accessors and cross-call
  borrows verified by a separate Rust consumer.
- Added concrete owned algebraic slots, with source-order initialization and
  borrowed variant payloads verified by a separate Rust consumer.
- Added concrete owned tuple slots, including nested tuples and borrowed
  elements verified by a separate Rust consumer.
- Added native trait methods with shared instance arguments, verified with
  independent instances and once-only initialization in a separate Rust consumer.
- Forwarded that instance through generic Arem trait calls, helper functions,
  and stateful `let*` dispatch.
- Enforced a [value restriction](higher-order.md#value-restriction) for strict
  non-callable bindings, including no-replay and incompatible-use regressions.

See [library contracts](library-traits.md) for the supported API and its limits.

## v0.1 language contracts (approved)

These semantics were proposed for approval and are now settled as the v0.1
contracts. Each is implemented and verified in the workspace test suite, and the
broader work each one gates can proceed on the approved contract.

1. **Rust-library initialization and error transport.** A Rust library has no
   automatic Arem entry point, particularly in no_std. Direction:
   an explicit initializer constructs an owned module/program context in source
    dependency order. Scalar, String, owned tuple, owned record, and owned algebraic slots
    and functions that read them use that context. Native trait methods that
    read initialized slots take a shared instance argument, which generic Arem
    calls forward. During initialization, concrete calls can read earlier slots
    without a completed instance. Other owned layouts still need lowering.
   Context-free first-order pure functions retain their current native Rust APIs.
     Library IO factories, including direct `pub foreign` exports, return inline
     thunks and can select actions using
    `if` or `match`. Records can store a boxed owned action, and direct owned
    IO parameters accept inline or boxed thunks. Rust Result is an ordinary native return value;
   the executable backend has no exception channel.
   Repeated initialization creates separate program instances.
   For broader contexts, the reusable exports borrow their context,
   and consuming exports move the required context or value. These ownership
   and error-transport contracts are the approved v0.1 contract for generated Rust APIs.

2. **Broader lifetime support.** Borrowed record fields and algebraic payloads
   in libraries and executables use `lifetime 'env` in generic headers and `&'env T` for
    explicit references. Callable record fields can name their environment
     with `+ 'env`. Opaque Rust-backed type mappings retain explicit lifetime
     arguments in library signatures and exported aliases. Record and algebraic
     declarations preserve explicit lifetime and type outlives bounds in Rust.
     Module-level Rust-library functions also preserve explicit outlives bounds
     from their binding headers. Executable specialization preserves the same
     bounds for fully applied named calls and concrete named partial applications.
     Rust-library partial applications preserve specialized outlives bounds
     and support named borrowed captures and single-stage results.

3. **Owned polymorphic values.** Strict non-callable bindings use a single
   storage type, with no generalization or initializer replay. Functions can
   construct fresh instances at different types. Callable staging keeps its
   existing restrictions on eligible recipes.

4. **Numeric capability contracts.** Operator bounds support Rust-style
    associated-output equalities such as `Add<'rhs, Output = 'out>`.
    Core.Num provides independent Zero and One traits, and Signed abs/signum
    preserve NaN and signed-zero behavior. Core.Num.Convert exposes native
    From/TryFrom bounds for explicit lossless and checked conversions.

## Remaining acceptance work

The [v0.1 acceptance matrix](v0.1-acceptance.md) separates the promised compiler
paths, their existing executable and Rust-consumer evidence, and the remaining
release checks. Broader work outside that bounded target is listed separately;
neither a green workspace run nor the presence of CI closes the release gate.
