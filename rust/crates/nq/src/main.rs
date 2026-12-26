//! `nq`: query anything with NQL.

mod args;
mod config;
mod failure;
mod inputs;
mod layout;
mod output;
mod refs;
mod report;
mod table;
mod workspace;
mod write;

use std::io::{IsTerminal, Write};
use std::process::ExitCode;
use std::time::Instant;

use nql::package::Run;
use nql::session::Prepared;

use crate::args::{Args, Color, Command, Format, USAGE};
use crate::failure::{Failure, Result};
use crate::layout::Paint;
use crate::workspace::Workspace;

/// Colours only on a terminal, unless asked.
fn paint(color: Color, terminal: bool) -> Paint {
    Paint(match color {
        Color::Always => true,
        Color::Never => false,
        Color::Auto => terminal && std::env::var_os("NO_COLOR").is_none(),
    })
}

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    // Queries are planned and run by recursion.
    let outcome = std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(move || {
            let args = args::parse(arguments);
            let color = args.as_ref().map_or(Color::Auto, |a| a.color);
            args.and_then(run).map_err(|failure| (failure, color))
        })
        .expect("a thread")
        .join();
    let Ok(outcome) = outcome else {
        // The panic is already printed.
        return ExitCode::from(failure::RUNNING);
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err((failure, color)) => {
            if !failure.message.is_empty() {
                let paint = paint(color, std::io::stderr().is_terminal());
                eprintln!("{} {}", paint.paint("31;1", "error:"), failure.message);
            }
            ExitCode::from(failure.code)
        }
    }
}

fn run(mut args: Args) -> Result<()> {
    let color = paint(args.color, std::io::stdout().is_terminal());
    match args.command {
        Command::Help => {
            print!("{USAGE}");
            return Ok(());
        }
        Command::Version => {
            println!("nq {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        Command::Packages | Command::Functions | Command::Schema | Command::Repl => {
            return Err(Failure::wrong("not yet"));
        }
        Command::Query | Command::Explain => {}
    }
    if let Some(file) = &args.file {
        let query = std::fs::read_to_string(file)
            .map_err(|error| Failure::source(format!("{file}: {error}")))?;
        args.query = Some(query.trim_end().to_string());
    }
    let Some(query) = args.query.clone() else {
        return Err(Failure::wrong(
            "no query: nq QUERY [INPUT…] (nq --help says more)",
        ));
    };

    let start = Instant::now();
    let mut workspace = Workspace::new(&args)?;
    let prepared = workspace.prepare(&query)?;
    let planned = start.elapsed();

    if args.command == Command::Explain {
        print!("{}", prepared.explain());
        return Ok(());
    }
    execute(&args, &workspace, &prepared, color)?;
    if args.time {
        let total = start.elapsed();
        let ms = |d: std::time::Duration| d.as_secs_f64() * 1000.0;
        eprintln!(
            "time: open {:.1} ms, plan {:.1} ms, run {:.1} ms",
            ms(workspace.opening),
            ms(planned.saturating_sub(workspace.opening)),
            ms(total - planned),
        );
    }
    Ok(())
}

fn execute(args: &Args, workspace: &Workspace, prepared: &Prepared, color: Paint) -> Result<()> {
    let run = Run::new();
    if let Some(output) = &args.output {
        let written = write::write(workspace, prepared, args, output)?;
        if let Some(to) = written.to {
            let rows = if written.rows == 1 { "row" } else { "rows" };
            eprintln!("wrote {} {rows} to {to}", written.rows);
        }
        return Ok(());
    }
    let format = args.format.unwrap_or(Format::Json);
    output::print(&workspace.session, prepared, format, color, &run)?;
    std::io::stdout().flush()?;
    Ok(())
}
