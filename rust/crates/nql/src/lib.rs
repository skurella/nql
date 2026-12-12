//! NQL: the parser and the planner, and, behind features, the default
//! catalogs, the in-memory executor and tooling.
//!
//! The core (`syntax`, `types`, `plan`) is always built. It knows no type
//! but `bool` and no operator or function: catalogs supply those, and `std`
//! is such a catalog, written against the same interfaces. See
//! `docs/directions/2026-12-09-rust-port.md`.
//!
//! Dependency rule: core modules never use `exec`, `std` or `tooling`, so
//! building without features checks it. By convention `syntax` does not use
//! `plan`.
//!
//! The module `std` shadows the standard library at the crate root: write
//! `::std::` there, and do not glob-import the crate root. It may be renamed.

pub mod plan;
pub mod syntax;
pub mod types;

#[cfg(feature = "exec")]
pub mod exec;
#[cfg(feature = "std")]
pub mod std;
#[cfg(feature = "tooling")]
pub mod tooling;
