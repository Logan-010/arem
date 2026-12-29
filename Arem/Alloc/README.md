# Alloc

Arem's portable allocation-backed namespace. It may depend on Rust `core` and
`alloc`, but not `std`.

- `Alloc.List`: boxed, immutable linked lists. `uncons` moves the head and
  tail out if present. `append (left, right)` joins two owned lists in order.
  `take (count, list)` keeps up to `count` elements from the front;
  `drop (count, list)` returns what remains after skipping them.
  `map` and `fold_left` consume each element in order. Pass
  `fold_left` a reusable callback and the pair `(initial, list)`; the callback
  receives `(accumulator, element)`. These functions use the native call stack.
- `Alloc.Vec`: `Vec<U8>` maps directly to Rust's owned byte buffer.
  `empty ()` and `singleton value` construct native buffers of any element type.
  `from_utf8_text` moves the bytes out of a `String`; `into_utf8_text` validates
  bytes and returns the native `FromUtf8Error` on failure.
  `to_list` and `from_list` convert between `Vec<'a>` and `List<'a>`, preserving
  element order and moving every element. These functions are pure and can
  be used without hosted `std`.
- `Alloc.String`: owned String evidence for Clone, Ord, PartialOrd, and PartialEq.
  `String.from` accepts `Str`, `String`, `Char`, and `List<Char>`. It consumes
  character lists in order and encodes them as UTF-8. To support another input
  type, import the `From` trait from `Alloc.String` and define
  `impl From<YourType> for String`.
  `chars` returns a `List<Char>` directly from an owned `String`, preserving
  Unicode scalar value order.

Import allocation-backed facilities explicitly. Core and its default Prelude do
not depend on Alloc.
