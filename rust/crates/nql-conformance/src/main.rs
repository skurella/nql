//! The command line: writes `unmatched.json`, describes a query and probes the
//! parser.

mod probe;

use std::env;
use std::fs;
use std::process::ExitCode;

use nql_conformance::describe::{describe, with_big_stack};
use nql_conformance::unmatched::to_text;
use nql_conformance::{UPDATE_COMMAND, find_unmatched, unmatched_path};

const USAGE: &str = "also:
  describe [--catalog NAME] QUERY
  parse-probe   (queries on stdin, one JSON string per line)";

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
        ["describe", query] => print_description(query, "university"),
        ["describe", "--catalog", catalog, query] => print_description(query, catalog),
        ["parse-probe"] => {
            with_big_stack(probe::run).unwrap_or_else(|error| panic!("parse-probe: {error}"));
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!("usage: {UPDATE_COMMAND}\n{USAGE}");
            ExitCode::FAILURE
        }
    }
}

fn print_description(query: &str, catalog: &str) -> ExitCode {
    let description = with_big_stack(|| describe(query, catalog));
    println!("{}", description.to_text());
    ExitCode::SUCCESS
}
