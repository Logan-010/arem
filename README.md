# Arem

<!--toc:start-->
- [Arem](#arem)
  - [AI Disclosure](#ai-disclosure)
  - [A Rust Extension of Monads - What?](#a-rust-extension-of-monads-what)
  - [A Rust Extension of Monads - Why?](#a-rust-extension-of-monads-why)
  - [A Rust Extension of Monads - How?](#a-rust-extension-of-monads-how)
  - [TO-DO](#to-do)
    - [Executable programs](#executable-programs)
    - [Documentation](#documentation)
    - [Standard library](#standard-library)
    - [Type checking](#type-checking)
    - [Algebraic types and matching](#algebraic-types-and-matching)
    - [Rust library emission](#rust-library-emission)
    - [Development](#development)
  - [Installation](#installation)
  - [Releases](#releases)
  - [Limitations (v0.1)](#limitations-v01)
<!--toc:end-->

## AI Disclosure

Arem utilized **heavy use** of AI in the development process. Specifically,
`GPT 6.1 Sol`, `GPT 6.2 Sol`, or `Qwen3.8:27b` when usage limits ran out. **I** did not *write*
most of the code in Arem. Hence, this project is not on
[my portfolio](https://Logan-010.github.io/portfolio).

Most if not all of my projects are written in (most) part or in whole by myself
(which is, hopefully human). I added this disclosure to responsibly admit that
this was made by an LLM and to not stain my personal reputation as a developer.

This language is mostly an experiment to see how well an LLM can write an entire
language and tooling, along with being my personal "dream language".

## A Rust Extension of Monads - What?

Arem is a purely functional programming language that compiles to, and can directly
interface with, Rust.

## A Rust Extension of Monads - Why?

I love Haskell. I hate the ecosystem and tooling. I love Rust's ecosystem and
tooling but dislike the syntax and the impurity. I love OCaml's syntax but the
ecosystem isn't there and its not pure.

Therefore, why not combine the three?

Think of Arem as OCaml's syntax, with Haskell's purity and types, with Rust's ownership
model.

## A Rust Extension of Monads - How?

Arem is developed in phases. First starting with language foundations.

Arem derives most of its syntax from OCaml. Simple, effective.

See [TO-DO](#to-do) for more of the how's.

## TO-DO

See [TODO.md](TODO.md) for the phased implementation checklist.

The workspace contains five binary crates under `bin/`:

- `aremc`: compiler/transpiler to Rust.
- `aremgo`: project scaffolding and build tooling.
- `aremfmt`: source formatter.
- `aremlsp`: language server.
- `aremdoc`: HTML API documentation generator.

The compiler can parse and type-check a pure subset across source modules and
emit native Rust libraries with generic functions and native Fn/FnOnce callback parameters, records, enums,
matching, and regular recursive data types. `aremdoc` can
generate documentation for the supported syntax subset. An initial typed executable backend supports
consuming, deferred console-output actions and Monad-dispatched `let*`. See
[the language design](docs/language.md) for approved requirements and open questions.

### Formatting

Install with `cargo install --path bin/aremfmt --locked`. `aremfmt Main.arem`
prints formatted source, `aremfmt --write Main.arem` updates it, and
`aremfmt --check Main.arem` exits nonzero if formatting is needed.
`aremfmt --diff Main.arem` previews edits as a unified diff with the same exit
status as `--check`. All three modes accept multiple files; `aremfmt` without
a file reads stdin.

The formatter preserves existing line breaks within code and derives two-space
indentation from declarations, delimiters, and expression bodies, so it can
repair incorrectly indented blocks. It normalizes horizontal spacing and keeps
comments and literal spellings intact. It checks syntax before writing and
does not change the program's tokens.

### Editor support

Install with `cargo install --path bin/aremlsp --locked` and configure your LSP
client to run `aremlsp` over standard input/output for `.arem` files. It
completes module paths in `open` and `unopen`, import selectors (including
constructors), in-scope names, qualified members, types, trait bounds, and
record fields. It suggests public exports from project modules, cached
dependencies, and bundled libraries, and adds or extends a selective `open`
when needed. Hover over an import path, or open its completion details, to
preview public exports and their signatures. Go to Definition opens modules
from their import paths and follows names and selectors to declarations in
project, dependency, and bundled library source. Hover and completion show
inferred types and function documentation from `aremdoc`, and type completion
shows generic parameters. The server checks unsaved buffers with both `aremc`
and Rust. Borrow errors highlight the Arem expression that caused the error.
Editors that support related diagnostic information can also show where the
value was moved, borrowed, or declared. A move out of a reusable function's
capture points at the move and explains when to use `fun once`.
Editor commands can format an unsaved document with the same rules as
`aremfmt`, show its declaration outline, fold imports, comments and declarations,
and highlight occurrences of a resolved name in the current file.

Quick fixes can import or qualify unresolved names and correct misspelled
module paths. **Organize Imports** sorts and deduplicates selectors in
single-line, comment-free import lists. It preserves the order of `open` and
`unopen` directives, which affects name resolution and module initialization.

For Aremgo projects, the server uses `Aremgo.toml` and `Aremgo.lock` and runs
`cargo check --offline` in scratch space with the project's resolved Rust
dependencies. Standalone files are checked with `rustc`, or with offline Cargo
if they use bundled Std modules with Rust crate dependencies. Run `aremgo check`
to populate missing dependency caches for projects. Cargo may run dependency build
scripts and procedural macros as part of checking a project.

For incremental syntax parsing and highlighting, use
[`tree-sitter-arem`](tree-sitter-arem/README.md). Its build instructions cover
the native parser and highlighting queries for `.arem` files.

### Executable programs

Use `aremgo` to scaffold and build executable projects:

```sh
aremgo new hello
cd hello
aremgo check
aremgo build
aremgo run
```

Install the tool with `cargo install --path bin/aremgo --locked` from this
repository. Running it requires Cargo; Arem Git dependencies also require Git.
Commands find the nearest `Aremgo.toml` in the current directory or its
ancestors. `check` type-checks Arem and runs Cargo's check on the generated Rust;
`build` compiles it, and `run -- <args>...` runs the binary from the project root.
The entry point is `src/Main.arem`. Generated Rust, Cargo files, and binaries
are under `target/aremgo/`.

Add a [unit test](docs/language.md#unit-tests) with `test name = expression`
in `src/`, or put integration tests in `tests/*.arem` using the same syntax.
`aremgo test` runs the unit tests and then each integration test file as a
separate Cargo test target. Integration tests can import public project
bindings and declared dependencies just like application code. To share
helpers, put them in a subdirectory, such as `tests/Common/Helpers.arem`,
and import them with `open Common.Helpers`; subdirectories aren't discovered
as test targets. Test filters and harness options go after `--`, for example
`aremgo test -- doubles_an_integer`.

Declare dependencies in `Aremgo.toml`:

```toml
[package]
name = "hello"
version = "0.1.0"

[dependencies]
Greetings = { git = "https://example.com/greetings.git", tag = "v1.0.0" }

[cargo.dependencies]
itoa = "1"
```

An Arem Git repository supplies an `Aremgo.toml` and a `src/` tree at its root.
`open Greetings.Message` imports `src/Message.arem` from that repository. Each
package has its own dependency aliases and resolves ordinary module imports
from its own `src/`. Aliases take precedence over matching local module
prefixes; `Core`, `Alloc`, `Std`, and `Test` are reserved. Git sources accept an
optional `branch`, `tag`, or `rev`; omitting all three selects the repository's
default `HEAD` on first resolution. Git submodules are not fetched.

The `[cargo]` table is copied into the generated `Cargo.toml` without its
`cargo.` prefix. Rename existing `[rust-dependencies]` sections to
`[cargo.dependencies]`. Aremgo still supplies the package name and version and
adds targets for generated Arem code.

```toml
[[cargo.bin]]
name = "example"
path = "src/main.rs"

[[cargo.bin]]
name = "example2"
path = "src/main2.rs"
```

Paths in Cargo target and dependency declarations are relative to the
`Aremgo.toml` that declares them. Set `default-run = "example"` in
`[cargo.package]` to select a Rust binary for `aremgo run`; otherwise an Arem
executable remains the default when present. Use Aremgo's top-level
`[workspace]` to select Arem workspace members.

Cargo resolves the project's declared dependencies even when they are used
only by native Rust code. Aremgo still selects only the dependencies that
generated Rust uses from imported Arem packages and the bundled standard
library. Paths declared in a Git dependency must stay inside its checkout.
Two declarations for the same Cargo dependency key must agree. Use
`arem-keep = true` if a dependency from an imported Arem package is only
referenced inside a Rust macro expansion.

Commit `Aremgo.lock` for reproducible executable builds. It records the
resolved Arem commits and separate Cargo graphs when build and test
dependencies differ. Successful commands reuse the pins for their target and
record its resolution; a branch advancing upstream does not
change its pin. To resolve all dependencies afresh, remove `Aremgo.lock` and
run a project command again.

#### Workspaces

Put an `Aremgo.toml` at the workspace root:

```toml
[workspace]
members = ["apps/*", "libs/messages"]
exclude = ["apps/old"]
default-members = ["apps/hello"]
```

Each member has its own `[package]`, `src/`, and optional `tests/`. The root
can also contain a `[package]`; otherwise it is a virtual root. From a
member, commands default to that package. From the root they use
`default-members` if set, otherwise the root package (or all members for a
virtual root). For example:

```sh
aremgo check --workspace
aremgo test -p messages -p hello
aremgo run -p hello --release -- hello-argument
```

`run` and `vendor` require one selected package. Member dependency graphs
are recorded in one root `Aremgo.lock`; members share the build directory and
Git checkout cache under the root's `target/aremgo`. Cargo dependencies still
follow the selected packages and targets.

A package can import a sibling by declaring a relative Arem path dependency
under `[dependencies]`, for example `Messages = { path = "../../libs/messages" }`.
Then `open Messages.Greeting` loads the sibling's `src/Greeting.arem`.
A member with `src/Main.arem` is executable; a member without it is a source
library, and `check`, `build`, and `test` validate its source modules.

#### Vendoring Rust dependencies

Installed tools carry Std's vendored Rust crates and their locked versions.
If all your project's Rust dependencies come from Std, `aremgo check`,
`build`, `run`, and `test` use that copy offline, even with an empty Cargo cache.
You do not need a project-local `vendor/` directory or Cargo configuration.

If your project adds its own Rust dependencies, run `aremgo vendor` to save the
combined graph in `vendor/`. Cargo uses a single source replacement per
registry or Git repository, so the project's vendor directory must cover both
its own crates and any crates it uses from Std. `aremgo vendor` includes
transitive registry and Rust Git dependencies for both the application and its tests.

Cargo prints source-replacement settings to stdout. Save or merge them into
the project's `.cargo/config.toml`. For a project without an existing config:

```sh
mkdir -p .cargo
aremgo vendor > .cargo/config.toml
CARGO_NET_OFFLINE=true aremgo build
```

Keep `Aremgo.lock`, `vendor/`, and the Cargo configuration together to
reproduce the build with an empty Cargo cache. `aremgo check`, `build`, `run`,
`test`, and the editor's Cargo check use the same configuration. Local Rust
path dependencies remain at their declared paths, and Arem Git dependencies
still need to be available separately.

To update the snapshot shipped with the tools, see
[Std's vendoring instructions](Arem/Std/README.md#updating-stds-vendored-rust-crates).

#### Rust macro examples

- [`examples/rust-macros`](examples/rust-macros) uses a local Rust crate to
  demonstrate `macro_rules!`, a function-like proc macro, and a type attribute
  proc macro. It prints the Rust `Debug` representation of a record containing
  `42`. It has no registry or Git dependencies.
- [`examples/serde-derive`](examples/serde-derive) uses Serde's `Serialize` and
  `Deserialize` derives, including a helper attribute that renames a field to
  `"id"`, and the typed JSON codec from `Std.Encoding.Json`.

Run `aremgo run` or `aremgo test` from either directory. The Serde example
uses the dependencies bundled with Std and builds offline. See the
[typed serialization guide](Arem/Std/README.md#typed-serialization) for Postcard,
JSON, TOML, and CBOR.

#### Futures and concurrency examples

Run the Arem demonstrations with `aremgo run` from
[`examples/concurrency`](examples/concurrency):

| Example | What it shows |
| --- | --- |
| [`Futures.arem`](examples/concurrency/src/Futures.arem) | Define an Arem async function, await it in an async block, and run the future with `block_on`. |
| [`AsyncTasks.arem`](examples/concurrency/src/AsyncTasks.arem) | Spawn a one-shot receive with `forkAsync`, send from a `forkIO` worker, and join both tasks. |
| [`Threads.arem`](examples/concurrency/src/Threads.arem) | Move an `MVar` handle into a dedicated `forkOS` thread and join it. |
| [`Synchronization.arem`](examples/concurrency/src/Synchronization.arem) | Wait for two FIFO semaphore permits, update an `IOVar`, and notify the caller through a zero-capacity channel. |

The project builds offline with bundled dependencies. For a manual `poll`
implementation that yields once, run `aremgo run` from
[`examples/concurrency/interop`](examples/concurrency/interop). That companion
uses a local Rust crate for polling and resolves Tokio through Cargo's registry
or cache. See the [Std concurrency guide](Arem/Std/README.md#concurrency) for the APIs.

#### Compiling a standalone source file

```ocaml
open Core.IO
open Std.IO

let main : IO<Unit> =
  let* _ = print_line "Hello" in
  let* _ = print_line "Arem" in
  pure ()
```

Emit Rust from [this example](examples/Hello.arem), compile it, and run it:

```sh
cargo run -p aremc -- --emit-rust-bin examples/Hello.arem -o target/arem_hello.rs
rustc --edition=2024 target/arem_hello.rs -o target/arem_hello
./target/arem_hello
```

Output files must be new. `--check` and emission never execute actions.
Run `aremc --check-rust Main.arem` to also check the generated Rust, without
linking or running it. Rust errors in generated code are reported at their
original `.arem` locations, with notes for related moves and borrows.
`aremgo check`, `aremgo build`, and `aremgo run` also report mapped errors from
the generated entry target at their Arem locations.
This mode is for standalone sources and checks the code the native backend
materializes, including the entry file's test bodies.
Use `aremgo` to compile programs that need external Rust crates, including
those required by bundled Std modules.
`Core.IO` defines its opaque `IO` wrapper, `pure`, `bind`, and
`unsafe_perform_io` in ordinary Arem source, without private compiler privileges.
Actions are deferred and consumed by execution; rebuild them to repeat effects.
`let*` is sugar for the standard Monad trait's
generic bind, selected by the action type—not a user-defined operator.

General `foreign` declarations expose Rust operations through IO. Fallible calls
return `IO<Result<T, E>>`, including `Std.IO.print_line`; match `Ok` or `Err`
explicitly. See [ordinary IO and Rust declarations](docs/ffi.md) and
[the recovery example](examples/Recover.arem).

This backend uses concrete Rust types, typed boxed closures, and
use-site specialization of function definitions, including typed recursive closure
factories with immutable captures. It does not use a
boxed-value interpreter. Polymorphic non-function
values, mutable cells, and
concurrency are not implemented. Existing `--emit-rust` remains the separate
Rust library backend, which also supports [native callback parameters](docs/library-callables.md).

Functions are curried: `let compose f g x = f (g x)` supports partial application,
and eligible bindings such as `let composed = compose identity identity` can be
used at multiple types. Strict initializer prefixes run once, not once per type
specialization. `fun once` and nested `FnOnce` types support consuming curry stages
without hidden cloning. See [higher-order semantics](docs/higher-order.md) and
[the runnable example](examples/HigherOrder.arem).

`open Core.Function` now provides `identity`, `apply`, `apply_once`, `compose`,
`compose_once`, `constant`, `constant_ref`, and `flip` as ordinary bundled Arem
source. Reusable callbacks use arrows; saved stages that move owned captures use
FnOnce explicitly. Function helpers require an explicit import. See [the combinator contracts](docs/function.md)
and [the runnable library example](examples/Function.arem).

### Portable Core and hosted Std

`Core` uses Rust `core` plus optional `alloc`, not hosted `std`. `Core.Prelude`
opens portable `Core.IO` internally; opens do not re-export names, so explicitly
open `Core.IO` for IO operations and `Std.IO` for `print_line`/`IoError`.

Emit a portable Rust library with:

```sh
cargo run -p aremc -- --emit-rust --no-std Library.arem -o library.rs
rustc --edition=2024 --crate-type=rlib library.rs
```

Live String code, allocating layouts, and opt-in `Alloc.String` evidence use
`alloc`. Default Prelude and the portable Core.IO Rust API require no allocator.
Generic records and enums support a [public Rust API](docs/library-data.md),
including matching, nonopaque constructors, public fields, and consuming updates.
Recursive layout edges use Box and alloc. Ordinary static traits and pure Rust
bridges have [native library contracts](docs/library-traits.md). Native callback
parameters, single-stage opaque closure results, and
[generic Rust type mappings](docs/ffi.md#generic-rust-types) are supported.
Records support [boxed single-stage callable fields](docs/library-data.md#callable-record-fields)
and [borrowed fields with explicit lifetimes](docs/library-data.md#borrowed-record-fields).
Rust libraries can return [deferred IO actions](docs/ffi.md#exporting-a-deferred-action-to-rust), including actions selected by `if` or `match`. Hosted
executables still use `--emit-rust-bin`. See [no_std support](docs/no-std.md).

### Documentation

Arem supports `--` line comments and nested `(* ... *)` block comments. Use
leading `(** ... *)` comments to document a top-level binding:

```ocaml
(** Adds two numbers. *)
let add x y = x + y -- An ordinary comment.
```

Generate documentation for [the example module](examples/Math.arem):

```sh
cargo run -p aremdoc -- examples/Math.arem --output target/aremdoc
```

Open `target/aremdoc/index.html` in a browser. The output directory defaults to
`target/aremdoc`; generation replaces its `index.html` file. Run
`cargo run -p aremdoc -- --help` for usage.

Documentation lists one module's top-level declarations (including private ones),
explicit signatures, and plain-text comments. Records, algebraic and foreign types,
traits, implementations, and foreign functions are included alongside lets, with
member navigation for fields, constructors, associated types, and methods.
Add `--infer` to include
checked types and trait constraints alongside the source signatures:

```sh
cargo run -p aremdoc -- --infer examples/Math.arem --output target/aremdoc-inferred
cargo run -p aremdoc -- --infer --core Core.Option --output target/aremdoc-option
cargo run -p aremdoc -- --infer examples/Documentation.arem --output target/aremdoc-declarations
```

Inferred documentation checks all reachable dependencies but renders only the
selected module. Imports resolve from the source file's directory by default;
`--source-root DIR` overrides this root when using `--infer` with a file.
Bundled Core modules retain their canonical names without a local Core directory.
Checking never executes code, including unsafe IO initializers, and failures leave
existing documentation unchanged. Like `aremc --check`, this does not run rustc's
ownership checks or validate Rust bridge evidence. The default syntax-only mode
can still document incomplete or not-yet-type-correct programs. Opaque constructors
and private fields of opaque records stay hidden, including their documentation.
Nonopaque records show all construction fields, even fields with private access;
implementation bodies and internal comments are omitted. See [documentation
behavior](docs/documentation.md). Markdown, multi-module pages, semantic reference
cross-links, and documentation tests remain planned.

### Standard library

[`Core/`](Core/README.md) is Arem's standard library, with PascalCase module names
and a Rust-inspired organization. Its initial pure modules are `Core.Bool`,
`Core.Cmp`, `Core.Num`, and the automatically opened `Core.Prelude`:

```ocaml
pub let bounded_magnitude value limit = min (abs value) limit
```

The compiler bundles these Arem sources, so no local standard-library directory
or runtime source-tree lookup is needed. The PascalCase `Core` namespace is
reserved; project files cannot replace it. Put `unopen Core.Prelude` before other
declarations to disable the implicit prelude for that module. Dependencies have
their own independent opt-outs. Primitive types such as `I32` and `Bool` remain known
without opening a module. `IO` is source-defined; open `Core.IO` to use it.

```sh
cargo run -p aremc -- --check examples/Core.arem
cargo run -p aremc -- --emit-rust examples/Core.arem
cargo run -p aremdoc -- --core Core.Cmp --output target/aremdoc-core-cmp
```

Comparison helpers `min`/`max` are now [Ord-generic](docs/comparison.md), with
consuming partial applications; floats require partial comparisons instead.
Numeric helpers `abs`/`signum` use [Signed](docs/numeric-traits.md#signed-magnitude-and-sign)
for signed integers and floats. Generic `Core.Option` and
`Core.Result` now provide algebraic types and pure helpers. Broader native traits,
iterators, collections, and concurrency APIs are planned,
not implemented standard-library parity with Rust. See [Core's scope](Core/README.md).

The numeric model replaces the removed `Int` builtin with
`U64`/`U32`/`U16`/`U8`, `I64`/`I32`/`I16`/`I8`, and `F64`/`F32`.
Rust-style suffixes such as `1u64` and `1.0f64` work in both native backends.
Unsuffixed literals infer their type from context, defaulting to I32/F64. Integers
follow Rust's overflow-check configuration (panic with checks enabled, wrap for
addition/subtraction/multiplication/negation with checks disabled); floats use
native IEEE behavior; there is no implicit
cross-type promotion. Rust-trait-generic standard-library math remains planned. See
[the numeric roadmap](docs/roadmap.md#fixed-width-numbers-and-trait-generic-math).
See [the runnable numeric example](examples/Numbers.arem) for suffixed literals,
contextual inference, U8 recursion, and floating-point patterns.
The [overflow example](examples/Overflow.arem) demonstrates the two Rust overflow-check settings.

The next [generic numeric trait milestone](docs/numeric-traits.md) has an approved
design, checked explicit bounds, and inferred ordinary trait predicates. Primitive
Rust-profile overflow, executable trait specialization, initial source-defined
Core-to-Rust bridges, and ordinary static library trait contracts are implemented.
Trait-driven [operator inference](docs/operators.md) and Ord-generic Core.Cmp /
Prelude min/max and Signed-generic Core.Num / Prelude abs/signum now work.

[Ordinary static traits](docs/traits.md) now support `Self`, associated types,
and concrete trait-qualified calls such as `Combine.combine 20i32 22` in typed
executables. See [the runnable trait example](examples/Traits.arem). The checker
also supports generic trait bounds and associated projections such as
`Combine.Output<'a>`; see [the checker example](examples/Constrained.arem).
Generic trait-method executable specialization and ordinary static Rust-library
trait emission now work; generic associated type library APIs remain future work.

### Type checking

```sh
cargo run -p aremc -- --check examples/Math.arem
```

Output:

```text
add : 'a -> 'b -> Core.Ops.Add.Output<'a, 'b> where 'a: Core.Ops.Add<'b>
square : I32 -> I32
```

The checker supports let polymorphism, higher-order and recursive functions,
optional annotations, source imports, and source-located diagnostics. It checks
the entry file's own `main` against `IO<Unit>` when present, but does not execute
or emit code. It also checks opaque wrappers, source-defined Monad implementations,
ordinary static traits with concrete dispatch,
and explicit foreign signatures. Blanket `open rust` imports remain unsupported. See
[the current checker limits](docs/language.md#initial-type-checker) for details.

Check [the multi-module example](examples/modules/Main.arem):

```sh
cargo run -p aremc -- --check examples/modules/Main.arem
```

`open Math.Arithmetic` loads `Math/Arithmetic.arem` from the entry directory and
makes values accessible as either `add` or `Math.Arithmetic.add`. A parent
`Math.arem` file is not required. The checker prints `answer : I32`.

Use `--source-root DIR` to choose a different import root. Missing modules,
cyclic imports, and errors inside dependencies produce source-located diagnostics.
See [module policies](docs/language.md#modules) for current export and lookup rules.

All module declarations are private by default. Use `pub let`, `pub type`,
`pub trait`, or `pub foreign` to expose an API. `pub type` exposes its constructors
unless declared `opaque`; public signatures cannot leak private types. `main`
does not need `pub`. Monad implementations target their action type directly:
`impl<'a> Monad for IO<'a>`, not a separate IOMonad marker.

Generic immutable records are also supported:

```ocaml
pub type Record<'a> = { name: String; pub data: 'a };
let record : Record<I32> = { name = "sample"; data = 41 }
let updated = { record with data = 42 }
```

Records support field access and nested/partial destructuring. Fields are private
unless marked `pub`; construction and consuming updates of nonopaque records can
still supply private fields. Opaque records prohibit external construction and
updates, but their public fields remain accessible. Record fields may contain
private named types without exporting those names. See [record semantics](docs/records.md)
and [the runnable example](examples/Records.arem), emitted with `--emit-rust-bin`.

Imports support selectors: `open Core.IO (IO, pure)` imports a type and a
function; `open Library (Box (Box))` imports only the wrapper constructor.
`unopen` uses the same syntax to hide selected unqualified imports, for example
`unopen Core.Prelude (abs)`. Qualified access remains available.

### Algebraic types and matching

```ocaml
open Core.Result (Result, Result (Ok, Err))

let describe result =
  match result with
  | Ok text -> text
  | Err _ -> "failed"
```

Declare variants with `pub type Result<'a, 'e> = Ok of 'a | Err of 'e`.
Matches must be exhaustive; subsumed/unreachable arms are errors.
Constructors may be nullary or carry one payload. Nested patterns such as
`Some (Ok value)`, primitive literals, binding/wildcard catch-alls, and Bool
`when` guards are supported. Guarded arms never establish exhaustive coverage.
See [the richer-pattern example](examples/Patterns.arem). Alternative patterns
remain deferred. Direct regular recursive types now use automatically boxed
layout edges; see [generic libraries and recursive data](docs/library-data.md)
and [the linked-list example](examples/Lists.arem).
See [the runnable Result example](examples/Result.arem), emitted with
`--emit-rust-bin`, and [the language guide](docs/language.md#algebraic-types-and-matching).

`let rec` also works in executables, including local captures, imported functions,
partial applications, and IO-producing recursion. See
[the recursive example](examples/Recursive.arem). Recursive calls use the Rust
stack; tail-call optimization and mutual/polymorphic recursion are not implemented.

### Rust library emission

Generate a library from Arem and call it from
[a Rust program](examples/rust_consumer.rs):

```sh
cargo run -p aremc -- --emit-rust examples/Math.arem -o target/arem_math.rs
rustc --edition=2024 --crate-type=lib --crate-name arem_math target/arem_math.rs -o target/libarem_math.rlib
rustc --edition=2024 examples/rust_consumer.rs --extern arem_math=target/libarem_math.rlib -o target/arem_consumer
./target/arem_consumer
```

The program prints `42`. Omit `-o` to write Rust to stdout. The compiler refuses
to overwrite an existing output file, including the input source; use a new
filename when repeating the example.

The library backend supports generic functions with native Fn/FnOnce parameters, fully applied
calls, source imports, recursion, local values, conditionals, matching, records,
enums, and primitive types. Arem
Numeric types map to the matching native Rust types, and strings use owned Rust
`String` values with native moves rather than hidden clones. The Rust API exposes only the entry module's
own `pub let` functions and public type declarations under their source names;
private helpers stay internal.

An initial tree-shaking pass preserves every public entry export and emits only
the functions they transitively call. Unused imported functions and entire dead
implementation modules are omitted, including unused `Core` helpers. All loaded
source is still type-checked, and strict initializers are never silently discarded.

Nested or runtime-selected closure results, callable data, top-level values, generic associated
type lowering, and IO entry points are not implemented. This produces a **Rust library**, not an
Arem executable; the Rust consumer above has its own host-side `main`. See
[backend limits](docs/language.md#initial-native-rust-backend) for details.

For generic records/enums and recursive trees, see
[DataLibrary.arem](examples/DataLibrary.arem). `Alloc.List` supplies an initial
immutable linked list with borrowed length/emptiness checks and consuming reverse.

Product types use OCaml's `A * B * C` syntax, with tuple values/patterns such as
`(a, b, c)`. `Alloc.List` uses `Nil | Cons of 'a * List<'a>` rather than a Node
record. See [product types](docs/products.md) and [Products.arem](examples/Products.arem).

Long-term goals include broader tree shaking and a Rust macro bridge. These are
tracked in [the roadmap](docs/roadmap.md). Exhaustive nested/literal matching and
guards are implemented by the executable backend; alternative/alias patterns are
implemented in match arms, function parameters, and `let*` bindings, while
value-let patterns such as `let x as (a, b) = e` remain future work.

### Development

Enter the development environment with `nix develop`, then run:

```sh
cargo check --workspace
cargo test --workspace
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
```

The existing Cargo configuration uses nightly-only compiler flags, so a nightly
Rust toolchain is required (provided by the Nix development shell).

## Installation

Arem ships as the `aremc` compiler. Build it from this workspace with a nightly
Rust toolchain (the Nix flake provides one):

```sh
# Development build inside the Nix shell
nix develop
cargo build --release -p aremc        # -> target/release/aremc

# Or a single packaged binary
nix build .#aremc
```

### Nix flake consumers

`nix build .#tools` provides `aremc`, `aremgo`, `aremfmt`, `aremlsp`, and
`aremdoc` together. You can also select them individually or use
`nix develop .#arem` for a shell with the packaged tools and Rust.

An application flake can use Arem as an input and build an installable
executable:

```nix
{
  inputs.arem.url = "github:Logan-010/arem";

  outputs = { self, arem }:
    let system = "x86_64-linux"; in {
      packages.${system}.default = arem.lib.${system}.buildAremPackage {
        pname = "hello"; # Name in the application's Aremgo.toml
        version = "0.1.0";
        src = ./.;
      };
      devShells.${system}.default = arem.devShells.${system}.arem;
    };
}
```

`nix build` installs the release binary at `result/bin/hello`. For a
workspace, point `src` at its root and use `pname` (or `package` if the
derivation name differs) to select the executable member. The builder
runs offline: bundled Std crates are built from Arem's embedded snapshot;
include the project's [Cargo vendor directory and config](#vendoring-rust-dependencies)
for additional registry or Git Rust crates. Local path dependencies must be
included in the build source.

### Cargo installation

To install it on your `PATH`, build the binary crate and copy the artifact:

```sh
cargo install --path bin/aremc --locked   # requires the nightly toolchain
```

Arem programs target **stable** Rust 2024, so the generated code only needs a
stable `rustc`. A typical check/emit/run flow with an installed `aremc`:

```sh
aremc --check examples/Hello.arem
aremc --emit-rust-bin examples/Hello.arem -o hello.rs
rustc --edition=2024 hello.rs -o hello
./hello
```

## Releases

Arem follows [semantic versioning](https://semver.org). Releases are published
as annotated git tags (`vX.Y.Z`) alongside a [changelog](CHANGELOG.md) and a
GitHub release. The current release is **v0.1.0**, the first public compiler
release.

- The guaranteed scope of each compiler release is its acceptance matrix
  ([v0.1 matrix](docs/v0.1-acceptance.md)); a green workspace run alone does not
  close the release gate.
- Pin a release tag for stable behavior. `main` tracks the in-development
  compiler and can be ahead of the latest release.
- Releases are distributed as annotated git tags. Build from source (above), or
  `cargo install --path bin/aremc --locked` against a tagged release.

## Limitations (v0.1)

v0.1 is a first compiler release. Its bounded scope is defined by the
[v0.1 acceptance matrix](docs/v0.1-acceptance.md). Notable capabilities that are
**not** yet supported:

- **Tree shaking** covers first-order functions only; generic specializations,
  types, traits, and executable initialization are not yet pruned.
- **Foreign dependencies** must be declared explicitly in
  `[cargo.dependencies]` for `aremgo` projects.
- **Callables**: runtime-selected polymorphic callables, callable results with
  more than two stages, and IO nested inside data containers are not yet
  supported.
- **Recursion**: mutual and type-changing recursion, and stack-safe execution,
  are not implemented; recursion uses the Rust stack.
- **Patterns**: alternative/alias patterns are not yet available in
  destructuring value-let bindings such as `let x as (a, b) = e`.
- **Standard library**: trait-based `Clone`/`Copy`/`Eq`/`Ord`, generic
  iterators, strings/collections, and formatting are not yet present.
- **Concurrency**: `IOVar`/`MVar` and general concurrency are not implemented.

These are tracked in the [roadmap](docs/roadmap.md) and [TODO.md](TODO.md).
