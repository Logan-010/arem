//! Source-aware parsing and pure-subset type checking for the Arem compiler.

pub mod codegen;
pub mod diagnostic;
pub mod executable;
pub mod infer;
pub mod lexer;
pub mod numeric;
mod operators;
pub mod parser;
pub mod project;
pub mod rust_diagnostics;
pub mod stdlib;
pub mod syntax;

/// Parse and check a source module with its default Prelude and bundled Core
/// imports. Never execute code or resolve project imports against the filesystem.
pub fn check(source: &str) -> Result<infer::CheckedModule, diagnostic::Diagnostic> {
    infer::check(&parser::parse(source)?)
}
