//! A query over one package's source, written through another package's writer:
//! a JSON log to a CSV report.
//!
//! `cargo run -p nql-rust --example etl`

use std::path::Path;

use nql::package::{Options, Package, Written};
use nql_rust::{Error, Session};

const LOG: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/logs.jsonl");

/// What each line of the log is read as.
const LINE: &str =
    "struct(ts: timestamp, level: text, msg: text, status: int?, duration_ms: float?)";

const REPORT: &str = "group(log, by: {level})\
    .{level, lines: count(value), failed: count(value[(status ?? 0) >= 400]), \
      slowest: max(value.duration_ms ?? 0.0)}";

/// Writes the report of the log's levels to `out`.
pub fn report(out: &Path) -> Result<Written, Error> {
    let mut nql = Session::new().with(nql_json::package());
    nql.open_location(Some("log"), LOG, Options::new().with("type", LINE))?;
    // Typed and planned before a file is made.
    let query = nql.prepare(REPORT)?;
    let out = out.to_str().expect("a path that is text");
    let mut writer = nql_csv::package().create(Options::at(out))?;
    Ok(query.write_to(writer.as_mut())?)
}

fn main() -> Result<(), Error> {
    let out = std::env::temp_dir().join("levels.csv");
    let written = report(&out)?;
    println!("{} rows to {}", written.rows, out.display());
    Ok(())
}
