//! NQL: parser, planner, and (with features) the standard catalogs, the
//! in-memory executor and tooling.

// TEMPORARY, until the core port lands: only what package authors need.
pub mod error;
#[path = "package/mod.rs"]
pub mod package;
pub mod syntax;
pub mod types;
