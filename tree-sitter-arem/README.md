# Tree-sitter grammar for Arem

`tree-sitter-arem` provides incremental parsing and syntax highlighting for
`.arem` files. The grammar covers Arem declarations, types, expressions,
patterns, and comments. `aremc` remains the authority for syntax and type errors.

## Build and test

The repository's Nix shell provides the pinned Tree-sitter CLI and a C compiler.
From the Arem repository root:

```sh
nix develop
cd tree-sitter-arem
tree-sitter generate --js-runtime native
tree-sitter build
tree-sitter test
```

Outside Nix, use Tree-sitter CLI 0.27 and a C compiler. If the CLI has no
embedded JavaScript runtime, install Node.js and run `tree-sitter generate`
without `--js-runtime native`. Generation produces the parser source and
node descriptions under `src/`; the native build produces `arem.so` on Linux
(`arem.dylib` on macOS, `arem.dll` on Windows). These outputs are generated
locally, not committed.

The tests check parse trees and the highlight captures asserted in
`test/highlight/`. Highlights distinguish built-in types, parameters, calls,
constructors, fields, and attributes. They also distinguish nested pattern
bindings from constructors, lifetimes from type variables, import and async
keywords, and escapes inside strings and characters.

To inspect a file and verify its highlights on Linux:

```sh
tree-sitter parse --lib-path ./arem.so --lang-name arem ../examples/Records.arem
tree-sitter query --lib-path ./arem.so --lang-name arem \
  queries/highlights.scm ../examples/Records.arem
```

## Editor integration

Register `.arem` as the `arem` file type and register the built parser as
language `arem` (`tree_sitter_arem` is the native entry point). Install
[`queries/highlights.scm`](queries/highlights.scm) in the editor's query
directory for that language. The parser uses Tree-sitter ABI 15 by default.
Run [`aremlsp`](../README.md#editor-support) alongside it for compiler
diagnostics, hover, and go-to-definition.

### Helix

Run `tree-sitter generate` as described above, then point Helix at the local
grammar directory. A Git grammar source needs a `rev` and generated parser
sources, so use a local `path` with this checkout instead.

Add the following to `~/.config/helix/languages.toml`, replacing the grammar
path with the absolute path to your checkout. If you already have a
`use-grammars.only` filter, add `"arem"` to that list.

```toml
[[grammar]]
name = "arem"
source = { path = "/absolute/path/to/arem/tree-sitter-arem" }

[language-server.aremlsp]
command = "aremlsp"

[[language]]
name = "arem"
scope = "source.arem"
file-types = ["arem"]
comment-token = "--"
language-servers = ["aremlsp"]
```

From the repository root, install the highlight query and build the grammar:

```sh
queries="${XDG_CONFIG_HOME:-$HOME/.config}/helix/runtime/queries/arem"
mkdir -p "$queries"
ln -s "$PWD/tree-sitter-arem/queries/highlights.scm" "$queries/highlights.scm"
hx --grammar build
hx --health arem
```

Both **Tree-sitter parser** and **Highlight queries** should be checked.
Restart Helix and open a file such as `hx examples/Hello.arem`.
