//! The `nql` command line.

mod describe;

use std::process::ExitCode;

const USAGE: &str = "usage:\n  nql describe [--catalog NAME] QUERY\n  nql conformance";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("describe") => describe_command(&args[1..]),
        Some("conformance") => {
            eprintln!("conformance: not implemented");
            ExitCode::FAILURE
        }
        _ => {
            eprintln!("{USAGE}");
            ExitCode::FAILURE
        }
    }
}

fn describe_command(args: &[String]) -> ExitCode {
    let mut catalog = "university".to_string();
    let mut query: Option<&str> = None;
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
            query = Some(arg);
        } else {
            eprintln!("{USAGE}");
            return ExitCode::FAILURE;
        }
    }
    let Some(query) = query else {
        eprintln!("{USAGE}");
        return ExitCode::FAILURE;
    };
    println!("{}", describe::describe(query, &catalog));
    ExitCode::SUCCESS
}
