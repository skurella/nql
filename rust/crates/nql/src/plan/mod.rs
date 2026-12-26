//! Plan: LQP nodes, node checks, plan text, scope, builder and the catalog
//! interfaces. Filled by C2 (nodes, catalog interfaces, text) and C4 (builder).

pub mod arguments;
pub mod builder;
pub mod catalog;
pub mod derive;
pub mod dynamic;
pub mod format;
pub mod functions;
pub(crate) mod keys;
pub mod lifts;
pub mod lookup;
pub mod node;
pub mod scope;
pub mod slots;
pub mod target;

#[cfg(test)]
mod tests;

#[cfg(all(test, feature = "std"))]
mod builder_tests;
pub mod direction;
pub mod ops;
