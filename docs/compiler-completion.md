# Compiler completion gate

The active objective is to finish `aremc` before expanding the project manager,
formatter, language server, or documentation app. This is not a claim that all
checker-supported programs already transpile.

## Delivered in this pass

- Preserved and validated the product-type/tuple-backed-list work.
- Added ordinary static native Rust traits and implementations, constrained
  library functions, associated outputs, and pure Rust-trait bridges.
- Kept foreign implementation evidence live and checked by rustc, even when no
  exported function calls it. Added native concrete foreign type aliases.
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

See [library contracts](library-traits.md) for the supported API and its limits.

## Decisions needed before the remaining implementation

Existing design documents explicitly leave these semantics open. The following
are proposals for user approval, not silently adopted language rules.

1. **Rust-library initialization and error transport.** A Rust library has no
   automatic Arem entry point, particularly in no_std. Proposed direction:
   an explicit initializer constructs an owned module/program context in source
   dependency order; exports capturing initialized values use that context.
   Context-free first-order pure functions retain their current native Rust APIs.
   General library IO APIs still need a representation for user-defined
   callable action types. Rust Result is now an ordinary native return value;
   the executable backend has no exception channel.
   Proposed repeated initialization creates separate program instances, not
   process-global mutable state. Reusable exports borrow their context; owned
   consuming exports move the required context/value. These ownership and
   error-transport contracts need approval before changing generated Rust APIs.

2. **Explicit lifetime syntax.** Borrowed results, callable environments, borrowed
   record fields, and generic foreign layouts need named relationships. Rust-style
   `&'env T` is a possible reference syntax, but generic lifetime declarations
   must be distinguished from existing OCaml-style type variables such as `'a`.
   One proposal is `lifetime 'env` in generic headers, retaining ordinary `'a`
   parameters for types. No new syntax is implemented in this pass.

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

- Remaining generic Core.Num APIs (operators and Core.Cmp min/max are implemented).
- First-class callable library results, callable-containing data, partial
  application, IO exports, and strict initialization contexts.
- Generic associated type library lowering, generic Monad constraints, explicit
  lifetimes, generic foreign types, and the approved polymorphic-value policy.
- A bounded v0.1 language contract and positive/negative compile-and-run tests
  for every promised executable/library feature combination.
- Full workspace and generated-Rust validation after each milestone. Adding CI
  does not by itself complete this gate.
