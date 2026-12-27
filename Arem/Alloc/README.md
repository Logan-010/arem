# Alloc

Arem's portable allocation-backed namespace. It may depend on Rust `core` and
`alloc`, but not `std`.

- `Alloc.List`: boxed, immutable linked lists. `uncons` moves the head and
  tail out if present. `map` and `fold_left` consume each element in order. Pass
  `fold_left` a reusable callback and the pair `(initial, list)`; the callback
  receives `(accumulator, element)`. These functions use the native call stack.
- `Alloc.Bytes`: `Vec<U8>` maps directly to Rust's owned byte buffer.
  `empty ()` and `singleton value` construct native buffers of any element type.
  `from_utf8_text` moves the bytes out of a `String`; `into_utf8_text` validates
  bytes and returns the native `FromUtf8Error` on failure. These are deferred
  `IO` actions through Rust FFI and can be used without hosted `std`.
- `Alloc.String`: owned String evidence for Clone, Ord, PartialOrd, and PartialEq.

Import allocation-backed facilities explicitly. Core and its default Prelude do
not depend on Alloc.
