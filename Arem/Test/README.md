# Arem Test

Test is an [Aremgo library project](../README.md). Run `aremgo check`,
`aremgo build`, or `aremgo test` from this directory.

The compiler bundles `src/Test.arem`, so other projects can `open Test`
without installing a separate package.

```ocaml
open Test

test doubles_an_integer =
  let actual = 21 + 21 in
  let expected = 42 in
  assert_eq (&actual) (&expected)
```

- `assert_true` and `assert_false` check a boolean.
- `assert_eq` and `assert_ne` borrow their actual and expected operands and use
  `Core.Cmp.PartialEq` evidence. They require neither `Clone` nor Rust `Debug`.
  Open `Alloc.String` for owned String equality.

Assertions return `Unit` on success and panic on failure, which fails the
test in the Rust harness. They do not print operand values. Use them in
[`test` declarations](../../docs/language.md#unit-tests) in `src/` or `tests/`.
