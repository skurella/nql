//! The lexer, the grammar and the AST; source spans, and how literals,
//! errors and query text are written.

pub mod ast;
pub mod ast_format;
pub mod error_format;
pub mod lexer;
pub mod literal_text;
pub mod parser;
pub mod pychar;
pub mod pyrepr;
pub mod span;
#[cfg(test)]
mod tests;
