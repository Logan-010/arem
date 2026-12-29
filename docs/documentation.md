# API documentation

`aremdoc` generates a self-contained `index.html` for one Arem module, using the
compiler's parser and retained documentation comments:

```sh
cargo run -p aremdoc -- examples/Documentation.arem --output target/aremdoc
cargo run -p aremdoc -- --infer examples/Documentation.arem --output target/aremdoc-checked
cargo run -p aremdoc -- --infer --core Core.IO --output target/aremdoc-io
cargo run -p aremdoc -- --infer --std Std.IO --output target/aremdoc-std-io
```

All top-level declarations are listed, including private declarations. This is a
module documentation view, not a filter of public Rust exports. The signatures
retain source visibility qualifiers and explicit annotations. Declaration and
member navigation use unique numeric anchors, so duplicate source names cannot
collide. Existing `binding-N` anchors retain their source-item indices in both
syntax-only and checked modes.

## Declarations and members

- **Bindings:** source signatures and leading comments, without initializer bodies.
- **Records:** generic parameters, fields, per-field `pub`, and field comments.
- **Algebraic types:** generic parameters, constructors/payload signatures, and
  constructor comments.
- **Foreign types:** the Rust mapping and their opaque nature.
- **Traits:** generic parameters, associated types (including type families),
  method signatures, and leading member comments in source order.
- **Pure Rust bridges:** the declared Rust trait path and per-method renames.
  A visible note distinguishes the purity promise from a proof.
- **Implementations:** target types, trait arguments, generic headers, associated
  definitions, and method signatures. Method bodies are never copied into HTML.
- **Foreign implementation evidence:** the `foreign impl` header and associated
  definitions, with a note that rustc validates the evidence.
- **Foreign functions:** explicit signatures and Rust paths, with a reminder
  that calls construct deferred IO actions and return Rust Result as a value.

Signatures, Rust paths, and declaration titles are HTML-escaped. Ordinary
comments and documentation comments embedded inside signature annotations or
implementation bodies are not displayed.

## Opacity and field visibility

Opaque algebraic types show their type header but hide every constructor,
payload, and constructor documentation comment.

Opaque records show **only public fields**, along with their public-field
comments. Private fields' names, types, and comments are omitted. A public field's
declared type remains visible even if that type's name is private. An ellipsis indicates
hidden fields. The page states that external construction and updates remain
forbidden even when public fields exist.

Nonopaque records show **all fields**, including fields with private access:
clients need those fields to use the approved external construction/update APIs.
Field `pub` qualifiers and a visibility note distinguish construction permissions
from reading or destructuring permissions. Private named field types may appear
in signatures; documenting their spelling does not export the type name.

```ocaml
pub type Record<'a> = {
  (** Required for construction, private access outside this module. *)
  name: String;
  (** Public data. *)
  pub data: 'a
};
```

## Comment attachment

Use standalone leading `(** ... *)` blocks immediately before a declaration or
member. Multiple leading documentation comments may attach; ordinary comments
between them are ignored. Member separators such as `;`, `,`, and constructor
`|` are permitted. Constructor comments may precede a pipe or follow a leading
pipe on the same line.

Inline trailing comments, comments inside bodies/signatures, and comments separated
from the next top-level declaration by `open`, `unopen`, or `;;` do not attach.
Hidden members still establish attachment boundaries, so private-field docs cannot
accidentally appear on the next public field or function. Trait and implementation
members retain their original source order, even when associated types and methods
are interleaved.

### Markdown and links

Documentation comments support CommonMark paragraphs, emphasis, lists, tables,
links, and fenced code blocks. Fences tagged `arem` use compiler-token coloring.
Use `[description](arem:name)` to link to a declaration on the same page or
`[description](arem:Type.member)` for a visible field, variant, or trait member.
An ambiguous, hidden, or unknown destination leaves the label as ordinary text.
Raw HTML is displayed as text and images display only their alternative text.
External link schemes are limited to HTTP, HTTPS, and mailto.

`aremlsp` shows the generated function signature and documentation in hover
and completion details. It uses these same comment attachment rules and the
declaration's current editor snapshot, including imported and auto-imported
functions. Undocumented functions still show their inferred types.

## Checked signatures

`--infer` checks the selected module and its reachable dependencies without running
code. It adds canonical inferred signatures for bindings, foreign functions, and
implementation methods where checker metadata is available. Trait declarations
already have explicit method signatures. Field/constructor/associated type displays
use declared source types rather than inventing inferred layouts.

For functions defined in Arem, the **Arguments** list pairs each source
parameter name or destructuring pattern with its inferred type, in call order.
This includes parameters introduced by a directly returned `fun` or `fun once`.
The type variables use the same names as in the inferred signature. Foreign
functions and trait declarations have no source argument names, so they show
their signatures without an Arguments list.

File imports resolve from the entry file's directory by default. Override this
using `--infer --source-root DIR`; this option does not apply to `--core`. Bundled
Core documentation uses canonical `Core.*` identities without a local standard
library directory. Dependencies are checked but do not receive extra HTML pages.

`--infer` is the front-end checker, not rustc. It does not perform borrow checking,
prove Rust bridge purity, or validate Rust implementation evidence. Syntax-only
mode remains available for incomplete or not-yet-type-correct programs; duplicate
names still receive distinct anchors in that mode.

## Output and limits

Generation replaces the selected output directory's `index.html`. Source parsing
and optional checking finish before any output directory is created or existing
page changed. Parsing/checking failures preserve the previous page and report source locations.
Generating documentation never executes IO actions or unsafe initializers.

Project-wide page generation, cross-module links, and documentation tests
remain future work. See [the complete example](../examples/Documentation.arem).
