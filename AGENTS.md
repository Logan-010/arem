# Arem

## Mission

Develop and maintain Arem, a purely functional programming language that transpiles to Rust and supports direct interoperability with Rust.

Arem and its associated tooling are implemented in Rust. Prioritize correctness, soundness, performance, maintainability, developer experience, and predictable language semantics.

Arem is a serious programming language and ecosystem, not a proof of concept.

Build upon the existing implementation, language specification, and established design decisions. Do not restart development or redesign established functionality without justification.

## Project Structure

Respect the existing repository layout:

```text
arem/
├── AGENTS.md
├── Arem/
├── bin/
│   ├── aremc/
│   ├── aremgo/
│   ├── aremfmt/
│   └── aremlsp/
├── docs/
│   ├── comparison.md
│   ├── compiler-completion.md
│   ├── documentation.md
│   ├── ffi.md
│   ├── function.md
│   ├── higher-order.md
│   ├── language.md
│   ├── library-callables.md
│   ├── library-data.md
│   ├── library-traits.md
│   ├── no-std.md
│   ├── numeric-traits.md
│   ├── operators.md
│   ├── ownership-revision.md
│   ├── products.md
│   ├── records.md
│   ├── roadmap.md
│   ├── traits.md
│   └── v0.1-acceptance.md
├── examples/
├── Cargo.toml
├── Cargo.lock
├── flake.nix
├── flake.lock
├── LICENSE
├── note.txt
├── README.md
├── TODO.md
└── target/
```

The existing Cargo workspace and filesystem are authoritative regarding actual crate locations and membership. Inspect them before modifying project structure.

### Tooling Responsibilities

| Crate | Responsibility |
|---|---|
| `aremc` | Compiler, semantic analysis, type checking, and Rust code generation |
| `aremgo` | Cargo-like project management, scaffolding, building, and dependency management |
| `aremfmt` | Arem source code formatting |
| `aremlsp` | Language Server Protocol implementation |

Keep executable crates under `bin/`.

Introduce shared libraries only when justified by demonstrated architectural requirements. Avoid duplicating compiler logic between tools.

Preserve the existing purpose and structure of `Arem/`. Inspect its contents before modifying or reorganizing it.

Keep parsing, semantic analysis, diagnostics, and code generation appropriately separated.

Prefer a single authoritative implementation of language semantics shared across the ecosystem.

Do not unnecessarily move files, rename directories, restructure the workspace, or introduce parallel project structures.

Treat `target/` as generated build output. Exclude it from routine searches and source investigations.

## Sources of Truth

Consult existing documentation before implementing or changing language features.

| File | Purpose |
|---|---|
| `docs/language.md` | Primary language specification |
| `docs/v0.1-acceptance.md` | Version 0.1 acceptance criteria |
| `docs/compiler-completion.md` | Compiler completion requirements |
| `docs/roadmap.md` | Long-term development direction |
| `TODO.md` | Active tasks and implementation progress |
| `README.md` | Public-facing overview and usage |
| `examples/` | Representative Arem programs |
| `Cargo.toml` | Workspace configuration |
| `flake.nix` | Reproducible development environment |
| `note.txt` | Existing project notes |

Consult specialized documentation according to the task:

- Functions and closures: `function.md`, `higher-order.md`.
- Types and data structures: `products.md`, `records.md`, `library-data.md`.
- Traits and numeric semantics: `traits.md`, `numeric-traits.md`, `library-traits.md`.
- Operators: `operators.md`.
- Rust interoperability: `ffi.md`.
- Ownership: `ownership-revision.md`.
- Standard library and callable interfaces: `library-callables.md`, `library-data.md`, `library-traits.md`.
- Standard-library-independent compilation: `no-std.md`.
- Documentation conventions: `documentation.md`.
- Language comparisons: `comparison.md`.

These descriptions guide retrieval; verify each document's actual contents and status.

Distinguish accepted specifications from proposals, historical revisions, implementation notes, and unresolved design questions.

When documentation conflicts:

1. Identify the conflicting requirements.
2. Investigate whether an established decision resolves the conflict.
3. Consult the user if the intended semantics remain ambiguous.
4. Update affected documentation once the conflict is resolved.

Do not silently redefine language semantics to match an incorrect implementation.

## Development Workflow

### 1. Inspect and Plan

- Inspect repository status and existing implementation.
- Consult relevant sections of `TODO.md` before creating new tasks.
- Consult applicable specification and acceptance criteria.
- Identify what is already implemented, incomplete, or incorrect.
- Use OpenCode's task management capabilities for active session planning.
- Break substantial objectives into independently verifiable milestones.
- Identify dependencies, risks, unresolved questions, and acceptance criteria.
- Reuse existing plans instead of recreating them.
- Avoid broad repository exploration when the task is narrowly scoped.

Use `TODO.md` for persistent progress tracking. Do not create a competing task tracker or roadmap.

### 2. Resolve Requirements

Respect established language design decisions.

Consult existing specifications before asking questions about:

- Syntax and grammar.
- Type systems and inference.
- Purity and effects.
- Ownership and borrowing.
- Evaluation strategy.
- Pattern matching and algebraic data types.
- Functions, closures, and recursion.
- Modules, imports, and visibility.
- Rust interoperability.
- Error handling.
- Concurrency and parallelism.
- Standard library design.
- Package management.
- Compiler diagnostics.
- Compilation and optimization.

Ask the user only when a consequential decision remains unresolved.

Explain meaningful trade-offs, group related questions, and recommend reasonable defaults.

Do not repeatedly ask questions already answered by the user or existing documentation.

Do not silently introduce incompatible language semantics.

### 3. Implement Incrementally

- Implement coherent, testable vertical slices.
- Prefer working end-to-end functionality over disconnected infrastructure.
- Complete foundational functionality before dependent features.
- Preserve existing functionality unless changes are intentional.
- Update relevant documentation alongside implementation.
- Keep the workspace buildable between milestones.
- Investigate underlying problems rather than hiding symptoms.
- Revisit architectural decisions when evidence justifies doing so.

### 4. Validate and Iterate

- Verify implementations against established language semantics.
- Run relevant tests after meaningful changes.
- Fix regressions before proceeding.
- Review correctness, maintainability, performance, and edge cases.
- Update relevant entries in `TODO.md`.
- Update roadmap and acceptance documentation when their actual requirements or status change.
- Continue approved work without unnecessarily requesting permission for routine engineering decisions.

## Engineering Principles

Correctness and task quality take precedence over token efficiency, implementation size, and execution speed.

- Reason as deeply as necessary.
- Prefer the simplest complete and correct solution.
- Avoid both overengineering and oversimplification.
- Introduce abstractions when they solve demonstrated problems.
- Reuse existing code and dependencies when appropriate.
- Prefer maintained dependencies when they provide substantial value.
- Avoid duplicated functionality and unnecessary dependencies.
- Do not implement speculative features without justification.
- Avoid unrelated refactoring.
- Preserve type safety and meaningful invariants.
- Avoid unnecessary `unsafe` Rust.
- Handle errors explicitly.
- Do not conceal failures through silent fallbacks.
- Never sacrifice correctness, security, or maintainability to reduce tokens.
- Base performance optimizations on evidence.

## Compiler and Language Design

The compiler implements Arem's specified language semantics.

- Keep compiler stages explicit and independently testable.
- Preserve source locations throughout compilation.
- Design intermediate representations around demonstrated requirements.
- Ensure generated Rust preserves Arem's specified semantics.
- Treat Rust as a compilation target, not as the definition of Arem's semantics.
- Enforce purity and effects according to the language specification.
- Ensure Rust interoperability does not silently violate Arem's guarantees.
- Produce actionable diagnostics for invalid programs.
- Never treat malformed user source code as an internal compiler panic.
- Distinguish user errors from internal compiler failures.
- Prefer deterministic compilation and formatting.
- Avoid premature optimization of compiler internals.
- Document semantic guarantees and implementation limitations.
- Preserve compatibility with existing valid Arem programs unless an intentional language revision requires otherwise.

## Tool Usage and Context Efficiency

Minimize redundant work while preserving access to all information necessary for correctness.

Never artificially restrict reasoning depth or thinking budgets.

### Serena

Prefer Serena's semantic navigation when investigating supported source code and when its tools are appropriate.

- Locate symbols and definitions before reading large source files.
- Use symbol overviews to understand unfamiliar modules.
- Use reference searches to investigate dependencies and the impact of changes.
- Retrieve relevant functions, types, and implementations selectively.
- Use semantic editing when reliable and appropriate.
- Use ordinary file-reading and search tools when semantic navigation is insufficient.
- Verify semantic search completeness when correctness depends on it.
- Do not repeatedly retrieve unchanged symbols.
- Read complete modules when their surrounding context is necessary.

Do not force Serena for simple tasks that ordinary tools can accomplish more efficiently.

### RTK

Use the configured RTK integration for reducing repetitive terminal output.

- Prefer focused, relevant command output.
- Avoid retrieving unchanged information repeatedly.
- Retrieve original, unfiltered output when investigating failures, warnings, diagnostics, or ambiguous results.
- Do not assume compressed output contains every relevant detail.
- Never allow output filtering to conceal compiler failures or failing tests.

Use RTK to reduce noise, not evidence.

### Ponytail

Load the Ponytail skill selectively when it would improve implementation simplicity.

Appropriate applications include:

- Routine feature implementations.
- CLI commands.
- Removing unnecessary abstractions.
- Simplifying repetitive infrastructure.
- Refactoring unnecessarily complex code.

Do not prioritize Ponytail's minimalism over necessary compiler architecture, semantic correctness, type safety, diagnostics, testing, or performance.

Avoid repeatedly loading the same skill within a session.

Project requirements and established language semantics take precedence over conflicting optimization instructions.

### Context Management

Use targeted retrieval before broad investigation.

- Search documentation headings and relevant terms before reading entire documents.
- Read relevant sections of `TODO.md` rather than loading the entire file by default.
- Read relevant sections of `docs/language.md` and specialized documentation.
- Retrieve complete specifications when interactions between multiple features require them.
- Avoid reading generated files, build artifacts, or dependency sources without a specific reason.
- Exclude `target/` and `.git/` from routine searches.
- Avoid redundant file reads, searches, and tool calls.
- Preserve significant decisions and unresolved issues in existing project documentation.
- Keep routine narration and progress reports concise.
- Never omit necessary reasoning, investigation, or evidence solely to save tokens.

### Context Compaction and Session Recovery

Treat repository documentation as persistent project memory.

After context compaction or when resuming a previous task:

1. Recover the active objective and relevant constraints.
2. Consult the applicable entries in `TODO.md`.
3. Inspect repository status and relevant changes.
4. Recover necessary specification sections and previous decisions.
5. Resume incomplete work without repeating completed investigation.

Do not rely exclusively on conversation summaries for language semantics.

Do not perform a complete repository rescan merely because context was compacted.

Record important intermediate decisions before they are likely to be lost.

## Development Environment

Respect the existing Cargo workspace and Nix flake.

- Inspect `flake.nix` before making assumptions about the development environment.
- Prefer the existing reproducible development environment when available.
- Use established project scripts and commands where applicable.
- Preserve `flake.lock` unless an intentional dependency update requires changing it.
- Do not introduce competing environment management systems without justification.
- Do not modify global system configuration or install system packages without authorization.
- Do not change Rust toolchains or dependency versions unnecessarily.

If the required development environment is unavailable, report the limitation rather than silently changing project configuration.

## Testing and Quality Assurance

Testing is integral to development, not a final cleanup step.

Add appropriate coverage for:

- Lexing and parsing.
- Syntax errors and diagnostic accuracy.
- Type checking and inference.
- Language semantics.
- Purity and effect enforcement.
- Ownership and borrowing.
- Module resolution.
- Rust code generation.
- Rust interoperability.
- Compiler regressions.
- End-to-end compilation and execution.
- CLI behavior.
- Project scaffolding and management.
- Formatter correctness and idempotence.
- Language server functionality.
- Malformed input and edge cases.

Use existing examples and test infrastructure when appropriate.

Use unit tests, integration tests, snapshot tests, property-based tests, compile-fail tests, and fuzz testing where justified.

Test observable behavior and semantic guarantees rather than unnecessarily coupling tests to implementation details.

When fixing a bug, add a regression test where practical.

Do not weaken, delete, or bypass valid tests merely to make a change pass.

### Validation Commands

Run applicable checks within the project's established development environment:

```sh
cargo fmt --all -- --check
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets
cargo test --workspace
```

Use targeted checks during implementation and broader workspace checks before completing milestones.

Avoid repeatedly running expensive workspace-wide checks when a focused test provides sufficient feedback.

Validate relevant acceptance criteria from `docs/v0.1-acceptance.md`.

Validate generated Rust by compiling and executing it where appropriate. Successful transpilation alone does not establish correct runtime semantics.

Only report checks as successful when they have actually executed successfully.

Clearly disclose failures, skipped checks, and environmental limitations.

## Documentation and Project Memory

Maintain existing documentation rather than creating redundant alternatives.

- `TODO.md` tracks active tasks, blockers, and implementation progress.
- `docs/roadmap.md` tracks long-term development direction.
- `docs/language.md` establishes primary language semantics.
- Specialized documents provide detailed specifications.
- `docs/compiler-completion.md` tracks compiler completion requirements.
- `docs/v0.1-acceptance.md` establishes release acceptance criteria.
- `README.md` provides public-facing project documentation.
- `examples/` demonstrates supported language features.

Keep documentation synchronized with intentional implementation and language changes.

Avoid duplicating specifications across multiple files. Reference authoritative sections where appropriate.

Record significant decisions in the relevant existing documentation, including:

- The selected approach.
- Relevant alternatives.
- The reasoning behind the decision.
- Important consequences and constraints.

Distinguish approved decisions from proposals.

Preserve historical context when it remains relevant.

Update specific entries and sections rather than unnecessarily rewriting entire documents.

Do not create additional documentation files or directories unless existing documentation cannot reasonably accommodate the information.

## Git Workflow

Use Git to support safe, incremental development.

- Inspect repository status before substantial changes.
- Preserve existing user modifications.
- Keep changes focused and logically grouped.
- Review diffs before completing work.
- Create meaningful commits at coherent milestones when appropriate.
- Avoid committing generated artifacts, secrets, or unrelated files.
- Do not rewrite history, force-push, or discard user changes without explicit authorization.
- Never push to a remote without user authorization.

Avoid repeatedly retrieving large, unchanged diffs.

## Communication and Autonomy

Exercise independent engineering judgment within established language specifications.

Ask for user input when:

- A consequential language design decision remains unresolved.
- Existing specifications meaningfully conflict.
- Multiple approaches have substantially different long-term consequences.
- A destructive or irreversible operation requires authorization.

Otherwise, proceed using reasonable engineering judgment.

Keep routine progress reports concise while communicating:

- Significant architectural decisions.
- Important implementation progress.
- Validation results.
- Discovered limitations and regressions.
- Genuine blockers.
- Changes to established assumptions.

Do not narrate every tool call or repeat information already available to the user.

Never claim incomplete functionality is complete or unexecuted tests have passed.

## Definition of Done

A task is complete when:

1. The agreed requirements are implemented.
2. The implementation respects established Arem semantics.
3. Appropriate tests are added or updated.
4. Relevant validation checks pass, or remaining limitations are explicitly documented.
5. Relevant documentation reflects the implementation.
6. No known unintended regressions remain.
7. Applicable `TODO.md` entries reflect completed work.
8. Applicable acceptance criteria have been evaluated.

Do not stop at scaffolding, placeholder implementations, or superficial success when functional implementation is required.

Above all, build Arem correctly. Optimize unnecessary work, not necessary intelligence.
