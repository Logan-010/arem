# Native ownership and Rust bridge revision

Approved design for the current implementation task:

- Native Rust moves and references replace automatic cloning of owned Arem values.
  `&Type` is a real shared reference and `&value` borrows. Use `&String`, not a
  separate `str` type. Arem does not implement its own borrow checker: rustc
  validates generated code. `--check` remains a front-end type/constraint check.
- Ordinary arrows and `fun` promise reusable `Fn` behavior. Consuming functions
  use `FnOnce<'argument, 'result>` and `fun once argument -> expression`.
- IO actions are consuming values. Execution and bind consume them; repeat an
  effect by constructing another action rather than implicitly sharing one.
- `pure foreign trait Name<'parameter> = rust "core::path::Trait" { ... }`
  is an explicit purity promise, not a purity proof. `pure` is contextual here so
  the existing IO function named `pure` remains available. `unsafe` is reserved
  for Rust unsafe blocks, not the purity promise.
- `foreign impl Name<Argument> for Type { type Output = ... }` supplies explicit
  implementation evidence. There is no Arem locality/orphan restriction, but
  duplicate resolved implementations are rejected.
- Trait parameters use explicit angle-bracket arguments, without defaults.
  Bounds use `'a: Trait<'b>`. Projections put Self first, then trait parameters,
  then the associated type's own parameters.
- Foreign method names match Rust by default, with optional renames such as
  `let less : &Self -> &Self -> Bool = rust "lt"`. Calls use native Rust UFCS.
- Bridge shared inputs are real references; owned results do not return borrowed
  Rust references. Mutable references, borrowed bridge results, explicit lifetime
  syntax, and trait objects remain deferred.
- External dependencies remain aremgo's responsibility. This task supports std/core
  paths, not compiler-managed Cargo dependencies.

This document records the design, not a claim that all migration steps are complete.
