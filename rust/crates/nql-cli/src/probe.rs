//! `nql parse-probe`: reads queries (one JSON string per line) on stdin and
//! prints, per query, Rust's `ast:` / `parse error:` section as a JSON line
//! `{"section": ..., "text": ...}`, the same as `python/tools/parse_probe.py`.

use std::io::{BufRead, Write};
use std::process::ExitCode;

use nql::syntax::ast_format::format_ast;
use nql::syntax::error_format::format_error;
use nql::syntax::parser::parse;

use crate::describe::indent;

pub fn run() -> ExitCode {
    crate::with_big_stack(|| {
        let stdin = std::io::stdin();
        let mut out = std::io::BufWriter::new(std::io::stdout());
        for line in stdin.lock().lines() {
            let line = line.expect("stdin");
            if line.is_empty() {
                continue;
            }
            let source: String = serde_json::from_str(&line).expect("a JSON string per line");
            let (section, text) = match parse(&source) {
                Ok(ast) => ("ast", indent(&format_ast(&ast))),
                Err(error) => ("parse error", indent(&format_error(&error, &source))),
            };
            let record = serde_json::json!({"section": section, "text": text});
            writeln!(out, "{record}").expect("stdout");
        }
        ExitCode::SUCCESS
    })
}
