//! Plan: LQP nodes, node checks, plan text, scope, builder and the catalog
//! interfaces. Filled by C2 (nodes, catalog interfaces, text) and C4 (builder).

pub mod catalog;
pub mod format;
pub mod functions;
pub mod node;
pub mod slots;

#[cfg(test)]
mod tests;
