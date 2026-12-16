//! Source-aware parsing and pure-subset type checking for the Arem compiler.

pub mod codegen;
pub mod diagnostic;
pub mod infer;
pub mod lexer;
pub mod parser;
pub mod project;
pub mod stdlib;
pub mod syntax;

/// Parse and check one source module without executing code or loading imports.
pub fn check(source: &str) -> Result<infer::CheckedModule, diagnostic::Diagnostic> {
    infer::check(&parser::parse(source)?)
}
