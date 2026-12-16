# Generic numeric traits: approved design and implementation stages

This is a staged design, not a claim that generic numeric traits already work.
The first stage adds binding-header syntax and preserves it in documentation.
The checker **rejects explicit generic headers**, including unbounded ones, until
it can enforce their semantics. Existing inferred polymorphism is unchanged.

## Approved direction

- Implement ordering and arithmetic, not ordering alone.
- Use inline Rust-style bounds with Arem type variables, for example:

  ```ocaml
  pub let min<'a: Ord> (left : 'a) (right : 'a) : 'a =
    if left <= right then left else right
  ```

- Multiple bounds use `+`; qualified bounds use Arem module paths:
  `let helper<'a: Core.Cmp.Ord + Clone> ...`. These names are illustrative;
  the corresponding Core trait APIs are not defined yet.
- Infer and generalize trait constraints for unannotated operator functions.
  For example, `let lesser x y = x < y` should become constrained-polymorphic,
  rather than defaulting its parameters to `I32`. Literal defaulting remains
  available when numeric literal types are otherwise unresolved.
- Declare arithmetic traits in Core as bridges to Rust arithmetic traits, not
  an independent checked-arithmetic hierarchy. Rust-associated outputs and
  interoperability must be represented faithfully, not erased into runtime
  numeric values.
- **The target integer overflow policy changes:** use Rust's profile-dependent
  operator behavior rather than always-checked arithmetic. Overflow checks are
  controlled by the Rust build configuration; disabling them permits wrapping
  addition, subtraction, multiplication, and negation. Division by zero and
  signed minimum divided by minus one still panic. Literal range checking is
  unaffected. Custom Rust trait implementations retain their own behavior.
- Use explicit Zero/One and signed-number capabilities for `abs`/`signum`.
  These signed helpers should accept signed integers and floats, not unsigned
  integers. Floats follow Rust's inherent methods: `abs` clears the sign bit,
  and `signum` returns positive/negative one even for positive/negative zero,
  and NaN for NaN. IEEE arithmetic remains native.
- Keep total and partial ordering distinct: Rust floats do not implement `Ord`.
  An `Ord`-bounded min/max must not accept floats merely because they support
  `<` and `<=`.

## Current behavior versus target

No trait predicates are currently inferred, resolved, or lowered for numeric
operators. Unannotated numeric functions still default to `I32`; Core.Cmp and
Core.Num remain I32-specific. Both backends still emit checked integer
operations, independently of Rust's overflow setting. That changes in a later
tested migration, not silently as a side effect of accepting syntax.

Current Core.Num uses comparisons for abs/signum. The approved float behavior
does not come from mechanically generalizing that implementation: comparison
branches would mishandle NaN and signed zero. Signed integer abs at the minimum
value must also follow the chosen Rust-profile overflow policy after migration.

The parser currently accepts named trait bounds, not parameterized trait bounds
or associated-output equalities. It preserves parameter/bound byte spans and
rejects duplicate parameters, duplicate bounds on one parameter, and malformed
headers. Existing type/implementation headers are unchanged. `aremdoc` is
syntax-based and may document these headers even though checking rejects them.

## Implementation sequence

1. Preserve explicit generic parameters and bounds in the syntax tree. Reject
   checking rather than treating bounds or explicit quantification as comments.
2. Generalize the Monad-specific trait/implementation representation to ordinary
   static methods, `Self`, and associated types without breaking Monad dispatch.
3. Resolve trait identities and introduce predicates in schemes. Instantiate,
   substitute, generalize, and propagate predicates across local bindings and
   imports. Explicit universal parameters must be checked rigidly, not unified
   with a convenient concrete type.
4. Implement ordinary Core Rust bridges, trait obligations and coherence checks,
   and public-interface visibility checks. Preserve the IO purity boundary.
5. Lower constrained definitions and calls in both native backends. Use native
   Rust types/traits, retaining specialization where the executable backend needs
   it. Migrate primitive integer operators to the selected profile behavior.
6. Migrate min/max and abs/signum; test Rust consumers, imported constrained
   functions, literal defaults, invalid bounds, float edge cases, and both
   overflow-check settings.

## Still requires design before implementation

- Rust trait bridge declaration/import syntax, associated-output constraints,
  right-hand operand parameters, and the initial supported operator trait set.
- General static trait/impl syntax, method selection, supertraits, orphan and
  overlap rules, and how Rust bridges assert purity for arbitrary implementations.
  A Rust arithmetic trait bound alone does not guarantee a pure implementation.
- How explicit bounds constrain an otherwise inferred signature, constraint
  ambiguity diagnostics, literal-to-generic conversion, and Zero/One APIs.
- Public Rust ABI details, borrowing/ownership for comparison methods, and which
  nonnumeric Rust types can satisfy Core ordering/arithmetic capabilities.

These are open questions, not permission to substitute hard-coded numeric type
masks for source-defined traits or to bypass the foreign IO safety contract.
