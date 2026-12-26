//! NQL: parser, planner, the in-memory executor, the package API and (with
//! features) the standard catalogs, the session and tooling.

pub mod change;
pub mod error;
pub mod exec;
pub mod maintain;
pub mod optimize;
pub mod package;
pub mod plan;
pub mod syntax;
pub mod types;

#[cfg(feature = "std")]
pub mod session;
#[cfg(feature = "std")]
#[path = "std/mod.rs"]
pub mod stdlib;
#[cfg(feature = "tooling")]
pub mod tooling;
