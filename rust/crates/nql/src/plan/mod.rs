//! The LQP nodes and their checks, the plan's text, and the catalog
//! interfaces (schema, type, function). See `docs/implementation/lqp.md`.

pub mod arguments;
pub mod builder;
#[cfg(all(test, feature = "stdlib"))]
mod builder_tests;
pub mod catalog;
pub mod format;
pub mod functions;
pub mod node;
pub mod scope;
pub mod slots;

#[cfg(test)]
pub(crate) mod test_support;
