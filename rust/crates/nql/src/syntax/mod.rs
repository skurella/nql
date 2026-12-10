//! Syntax: spans, lexer, grammar, AST, AST text and parse errors. The lexer,
//! grammar and AST are filled by C1; `span`, `error_format` and `pychar` are here.

pub mod error_format;
pub mod pychar;
pub mod span;
