# Alloc

Arem's portable allocation-backed namespace. It may depend on Rust `core` and
`alloc`, but not `std`.

- `Alloc.List`: boxed, immutable linked lists.
- `Alloc.String`: owned String evidence for Clone, Ord, PartialOrd, and PartialEq.

Import allocation-backed facilities explicitly. Core and its default Prelude do
not depend on Alloc.
