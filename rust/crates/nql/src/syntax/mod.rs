//! Syntax: spans, lexer, grammar, AST, AST text and parse errors. The lexer,
//! grammar and AST are filled by C1; `span`, `error_format` and `pychar` are here.

pub mod ast;
pub mod ast_format;
pub mod error_format;
pub mod lexer;
pub mod names;
pub mod parser;
pub mod pychar;
pub mod pyrepr;
pub mod span;
#[cfg(test)]
mod tests;
