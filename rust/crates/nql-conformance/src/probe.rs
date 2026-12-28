//! `parse-probe`: reads queries on stdin, one JSON string per line, and prints
//! Rust's `ast:` / `parse error:` section of each as a JSON line
//! `{"section": ..., "text": ...}`, as `python/tools/parse_probe.py` does.

use std::io::{self, BufRead, Write};

use nql_conformance::describe::describe;
use nql_conformance::description::Stage;

/// Probe every line of stdin. No stage reads a catalog yet.
pub fn run() -> io::Result<()> {
    let mut out = io::BufWriter::new(io::stdout().lock());
    for line in io::stdin().lock().lines() {
        let line = line?;
        if line.is_empty() {
            continue;
        }
        let query: String = serde_json::from_str(&line).expect("a JSON string per line");
        let description = describe(&query, "university");
        let section = description
            .section_of(Stage::Ast)
            .expect("every query has an `ast` section");
        let record = serde_json::json!({"section": section.header.name(), "text": section.text});
        writeln!(out, "{record}")?;
    }
    out.flush()
}
