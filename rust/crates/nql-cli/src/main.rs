//! The `nql` command line.

mod conformance;
mod describe;
mod outcomes;
mod probe;
mod rules;

use std::process::ExitCode;

const USAGE: &str = "usage:\n  nql describe [--catalog NAME] QUERY\n  nql conformance [--stages ast,type,plan,result]\n  nql outcomes QUERIES.json OUT.json
  nql parse-probe   (queries as JSON strings, one per line, on stdin)";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("describe") => describe_command(&args[1..]),
        Some("conformance") => conformance::run(&args[1..]),
        Some("outcomes") => outcomes::run(&args[1..]),
        Some("outcomes-worker") => outcomes::worker(),
        Some("parse-probe") => probe::run(),
        _ => {
            eprintln!("{USAGE}");
            ExitCode::FAILURE
        }
    }
}

/// Run `f` on a thread with a 64 MB stack, as the query stages recurse.
pub fn with_big_stack<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(f)
        .expect("spawn")
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}

fn describe_command(args: &[String]) -> ExitCode {
    let mut catalog = "university".to_string();
    let mut query: Option<String> = None;
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        if arg == "--catalog" {
            match rest.next() {
                Some(name) => catalog = name.clone(),
                None => {
                    eprintln!("{USAGE}");
                    return ExitCode::FAILURE;
                }
            }
        } else if query.is_none() {
            query = Some(arg.clone());
        } else {
            eprintln!("{USAGE}");
            return ExitCode::FAILURE;
        }
    }
    let Some(query) = query else {
        eprintln!("{USAGE}");
        return ExitCode::FAILURE;
    };
    println!(
        "{}",
        with_big_stack(move || describe::describe(&query, &catalog))
    );
    ExitCode::SUCCESS
}
