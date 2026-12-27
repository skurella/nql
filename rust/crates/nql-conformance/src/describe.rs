//! Rust's description of a query.

use crate::description::{Description, Stage};

/// The stages Rust has built: none yet.
pub const BUILT: &[Stage] = &[];

/// What the built stages make of `query` on the catalog named `catalog`.
pub fn describe(query: &str, _catalog: &str) -> Description {
    Description::new(query.to_string(), Vec::new(), "Rust's description")
}
