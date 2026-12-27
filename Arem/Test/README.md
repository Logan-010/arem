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
- `assert_some` and `assert_ok` consume an `Option` or `Result` and return its
  payload. They panic on `None` or `Err` and require no `Debug` evidence.

Boolean and equality assertions return `Unit` on success. Any assertion panic
fails the test in the Rust harness. Assertions do not print operand values. Use them in
[`test` declarations](../../docs/language.md#unit-tests) in `src/` or `tests/`.
