//! NQL: parser, planner, and (with features) the standard catalogs, the
//! in-memory executor and tooling.

pub mod error;
pub mod plan;
pub mod syntax;
pub mod types;

#[cfg(feature = "exec")]
pub mod exec;
#[cfg(feature = "std")]
#[path = "std/mod.rs"]
pub mod stdlib;
#[cfg(feature = "tooling")]
pub mod tooling;
