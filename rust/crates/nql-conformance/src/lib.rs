//! Checks Rust against Python's snapshots.
//!
//! A snapshot holds the description Python writes for one query. This crate
//! reads them, builds Rust's description of the same query and compares the
//! two, stage by stage. `unmatched.json` lists the queries and stages that
//! differ; the test in `tests/conformance.rs` fails when the list is not what
//! the comparison finds.

pub mod compare;
pub mod corpus;
pub mod departures;
pub mod describe;
pub mod description;
pub mod outcomes;
pub mod python;
pub mod snapshot;
pub mod unmatched;

use std::fs;
use std::path::{Path, PathBuf};

use crate::compare::compare_families;
use crate::describe::{BUILT, describe, with_big_stack};
use crate::python::read_python;
use crate::unmatched::Unmatched;

/// The command that writes `unmatched.json`.
pub const UPDATE_COMMAND: &str = "cargo run -p nql-conformance -- update";

/// The root of the repository, three directories above the crate's.
pub fn repository_root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(3)
        .expect("the crate is three directories below the root")
}

/// The path of `unmatched.json`.
pub fn unmatched_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("unmatched.json")
}

/// The queries and stages where Rust differs from Python now, `departures`
/// applied to Python's descriptions.
pub fn find_unmatched() -> Unmatched {
    let python = departures::apply_to(read_python());
    with_big_stack(|| compare_families(&python, BUILT, describe))
}

/// The text of the file at `path`. Panics, naming the file, if it cannot be
/// read.
pub fn read_file(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}
