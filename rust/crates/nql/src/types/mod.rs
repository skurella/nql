//! Types: kinds, cardinality, alignment, `NqlType`, walks and values.

pub mod alignments;
pub mod cardinality;
pub mod decimal;
pub mod domain;
pub mod element;
pub mod order;
pub mod syntax;
pub mod time;
pub mod ty;
pub mod value;
pub mod walk;

#[cfg(test)]
mod tests;
