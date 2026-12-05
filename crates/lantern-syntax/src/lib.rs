//! Lexer, parser and syntax tree for Lantern's Lua dialect. No dependency on
//! the compiler or VM, so tooling can parse without creating a VM.

pub mod ast;
pub mod lexer;
pub mod parser;

pub use parser::parse;

/// Byte range plus the 1-based line of its start. No column is recorded.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Span {
    pub start: u32,
    pub end: u32,
    pub line: u32,
}

impl Span {
    pub fn merge(self, o: Span) -> Span {
        Span { start: self.start.min(o.start), end: self.end.max(o.end), line: self.line.min(o.line) }
    }
}

/// The first error found; parsing does not recover.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyntaxError {
    pub message: String,
    pub span: Span,
}

impl std::fmt::Display for SyntaxError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.span.line, self.message)
    }
}

impl std::error::Error for SyntaxError {}
