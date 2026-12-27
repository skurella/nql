//! Types and values.
//!
//! - [`alignment`]: what tells the list level it comes from apart from others.
//! - [`cardinality`]: the axes of a type's outer list levels.
//! - [`nql_type`]: what a type is, and comparing and composing types.
//! - [`type_text`]: a type as text.
//! - [`value`]: values, and checking them against a type.

pub mod alignment;
pub mod cardinality;
pub mod nql_type;
pub mod type_text;
pub mod value;

#[cfg(test)]
mod test_support;
