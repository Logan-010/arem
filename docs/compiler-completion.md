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
   type-only generic mappings in both backends.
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
- Added allocation-free runtime selection of single-stage library callables,
  preserving native `Fn` and `FnOnce` contracts.
- Added boxed single-stage record fields, verifying repeatable `Fn` calls and
  consuming `FnOnce` moves across the Rust-library boundary.
- Added owned deferred IO fields in records; separate Rust consumers verify
  deferred execution, native Result, and consuming field ownership.
- Added direct owned IO parameters with native generic thunks, verified with
  a separate Rust consumer.
- Added named lifetimes for borrowed record fields in the Rust library backend;
  separate Rust consumers verify both valid borrows and rejected escapes.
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

See [library contracts](library-traits.md) for the supported API and its limits.

## Decisions needed before the remaining implementation

Existing design documents explicitly leave these semantics open. The following
are proposals for user approval, not silently adopted language rules.

1. **Rust-library initialization and error transport.** A Rust library has no
   automatic Arem entry point, particularly in no_std. Proposed direction:
   an explicit initializer constructs an owned module/program context in source
   dependency order. Scalar, String, and owned record slots and functions that read them
   use that context; other owned layouts and stateful trait methods still need an API.
   Context-free first-order pure functions retain their current native Rust APIs.
    Library IO factories return inline thunks and can select actions using
    `if` or `match`. Records can store a boxed owned action, and direct owned
    IO parameters accept inline or boxed thunks. Rust Result is an ordinary native return value;
   the executable backend has no exception channel.
   Repeated initialization creates separate program instances.
   For broader contexts, the proposed reusable exports borrow their context,
   and consuming exports move the required context or value. These ownership
   and error-transport contracts need approval before changing generated Rust APIs.

2. **Broader lifetime support.** Borrowed record fields in libraries and executables and
   their APIs now use `lifetime 'env` in generic headers and `&'env T` for
   explicit references. Callable environments and foreign layouts still need
   lifetime support.

3. **Owned polymorphic values.** Native Rust storage has one concrete type. A
   strict, owned value cannot be independently specialized at arbitrary types by
   replaying its initializer or silently cloning it. Proposed direction: a value
   restriction for runtime-owned containers and selected callables, with
   generalization only where a closed constructor/staging recipe is proven safe.
   This must be explicit in the v0.1 contract, not treated as accidental backend
   behavior.

4. **Numeric capability contracts.** Operator bounds need associated-output
   equalities for many useful generic signatures. Proposed syntax follows Rust's
   argument lists, for example `Add<'rhs, Output = 'out>`. Source-defined
   Zero/One/Signed capabilities still need their API settled. Float abs/signum
   must preserve NaN and signed-zero behavior, not merely generalize integer
   comparison branches. Their ordinary source wrappers also depend on the IO /
   pure Rust-boundary contract above.

## Remaining acceptance work

- Separate generic Zero/One and conversion APIs; Signed-generic Core.Num and
  Prelude abs/signum, operators, and Core.Cmp min/max are implemented.
- Nested callable library results, broader callable-containing layouts, remaining partial
  application, IO exports, and strict initialization contexts.
- Broader lifetime support (including in
  foreign types), and the approved polymorphic-value policy.
- A bounded v0.1 language contract and positive/negative compile-and-run tests
  for every promised executable/library feature combination.
- Full workspace and generated-Rust validation after each milestone. Adding CI
  does not by itself complete this gate.
