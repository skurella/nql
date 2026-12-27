//! The command that writes `unmatched.json`.

use std::env;
use std::fs;
use std::process::ExitCode;

use nql_conformance::unmatched::to_text;
use nql_conformance::{UPDATE_COMMAND, find_unmatched, unmatched_path};

fn main() -> ExitCode {
    let arguments: Vec<String> = env::args().skip(1).collect();
    let words: Vec<&str> = arguments.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["update"] => {
            let path = unmatched_path();
            let unmatched = find_unmatched();
            fs::write(&path, to_text(&unmatched))
                .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
            let queries: usize = unmatched.values().map(|queries| queries.len()).sum();
            println!("{}: lists {queries} queries", path.display());
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!("usage: {UPDATE_COMMAND}");
            ExitCode::FAILURE
        }
    }
}
