//! `nq`: query anything with NQL.

mod args;
mod catalog;
mod config;
mod explain;
mod failure;
mod follow;
mod inputs;
mod keep;
mod layout;
mod live;
mod lone;
mod output;
mod places;
mod refs;
mod repl;
mod report;
mod schema;
mod screen;
mod serve;
mod shape;
mod state;
mod status;
mod table;
mod views;
mod why;
mod workspace;
mod write;

use std::io::{IsTerminal, Write};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, Once};
use std::time::{Duration, Instant};

use nql::package::{redact, Run};
use nql::session::Prepared;

use crate::args::{Args, Color, Command, Format, USAGE};
use crate::failure::{Failure, Result};
use crate::layout::Paint;
use crate::workspace::Workspace;

/// The run that Ctrl-C cancels, so that what is half done is cleared away.
static INTERRUPTIBLE: Mutex<Option<Run>> = Mutex::new(None);

/// Colours only on a terminal, unless asked.
fn paint(color: Color, terminal: bool) -> Paint {
    Paint(match color {
        Color::Always => true,
        Color::Never => false,
        Color::Auto => terminal && std::env::var_os("NO_COLOR").is_none(),
    })
}

/// Whether the run is one Ctrl-C is the normal end of, however long it takes
/// to finish what it keeps.
static FOLLOWING: AtomicBool = AtomicBool::new(false);

/// The file being written.
static WRITING: Mutex<Option<String>> = Mutex::new(None);

/// How long a cancelled run has to end by itself.
const GRACE: Duration = Duration::from_millis(500);

fn writing(path: &str) {
    *WRITING.lock().expect("the file") = Some(path.to_string());
}

/// Removes the temporary files of this process beside the file being written,
/// and ends as an interrupted program does.
fn abandon() -> ! {
    if let Some(path) = WRITING.lock().expect("the file").take() {
        let path = std::path::Path::new(&path);
        let directory = path.parent().filter(|p| !p.as_os_str().is_empty());
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let start = format!(".{name}.{}-", std::process::id());
        let entries = std::fs::read_dir(directory.unwrap_or(std::path::Path::new(".")));
        for entry in entries.into_iter().flatten().flatten() {
            let file = entry.file_name().to_string_lossy().into_owned();
            if file.starts_with(&start) && file.ends_with(".tmp") {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
    std::process::exit(130)
}

/// On Ctrl-C, cancels `run`; where that does not end it, or nothing is running,
/// ends the program.
fn interrupt(run: &Run) {
    static HANDLER: Once = Once::new();
    *INTERRUPTIBLE.lock().expect("the run") = Some(run.clone());
    HANDLER.call_once(|| {
        // Where it cannot be set, Ctrl-C ends the program as ever.
        let _ = ctrlc::set_handler(|| {
            match &*INTERRUPTIBLE.lock().expect("the run") {
                Some(run) if !run.is_cancelled() => run.cancel(),
                _ => abandon(),
            }
            if FOLLOWING.load(Ordering::Relaxed) {
                return;
            }
            // A read that waits for a pipe does not see that it is cancelled.
            std::thread::sleep(GRACE);
            abandon();
        });
    });
}

/// `interrupt` for a run that Ctrl-C is the normal end of.
fn interrupt_following(run: &Run) {
    FOLLOWING.store(true, Ordering::Relaxed);
    interrupt(run);
}

/// Nothing is running that Ctrl-C would cancel.
fn uninterrupted() {
    *INTERRUPTIBLE.lock().expect("the run") = None;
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
                let message = redact(&failure.message);
                eprintln!("{} {message}", paint.paint("31;1", "error:"));
            }
            ExitCode::from(failure.code)
        }
    }
}

/// Writes `text` to standard output.
fn emit(text: &str) -> Result<()> {
    let mut out = std::io::stdout().lock();
    out.write_all(text.as_bytes())?;
    out.flush()?;
    Ok(())
}

fn run(mut args: Args) -> Result<()> {
    let color = paint(args.color, std::io::stdout().is_terminal());
    match args.command {
        Command::Help => return emit(USAGE),
        Command::Version => return emit(&format!("nq {}\n", env!("CARGO_PKG_VERSION"))),
        Command::Packages => {
            let session = workspace::session();
            let text = catalog::packages(&session, args.query.as_deref(), color)?;
            return emit(&text);
        }
        Command::Functions => {
            let session = workspace::session();
            let text = catalog::functions(&session, args.query.as_deref(), color)?;
            return emit(&text);
        }
        Command::Schema => return schema(&args, color),
        Command::Repl => return repl::run(args),
        Command::Serve => return serve::run(&args),
        Command::Run => return views::run(&args),
        Command::Status => return status::status(&args),
        Command::Query | Command::Explain | Command::Why => {}
    }
    if let Some(file) = &args.file {
        let query = std::fs::read_to_string(file)
            .map_err(|error| Failure::source(format!("{file}: {error}")))?;
        args.query = Some(query.trim_end().to_string());
    }
    let Some(mut query) = args.query.clone() else {
        return Err(Failure::wrong(
            "no query: nq QUERY [INPUT…] (nq --help says more)",
        ));
    };
    if let Some(input) = lone::location(&args, &query)? {
        args.inputs.push(input.input);
        args.query = None;
        if input.holds_tables {
            return schema(&args, color);
        }
        query = "it".to_string();
        args.query = Some(query.clone());
    }

    let start = Instant::now();
    let mut workspace = Workspace::new(&args)?;
    // A query of the configuration is explained by what it says.
    if args.command == Command::Explain {
        let configured = workspace.config.as_ref();
        if let Some(named) = configured.and_then(|c| c.queries.get(query.trim())) {
            query = named.value.trim_end().to_string();
        }
    }
    let prepared = workspace.prepare(&query)?;
    let planned = start.elapsed();

    if args.command == Command::Why {
        let path = args.path.as_deref().unwrap_or_default();
        return emit(&why::why(&prepared, &query, path, args.format, color)?);
    }
    if args.command == Command::Explain && args.follow {
        let standing = prepared.standing()?;
        return emit(&explain::follow(&standing, &query, args.final_rows, color));
    }
    if args.command == Command::Explain {
        return emit(&match args.full {
            true => prepared.explain(),
            false => explain::explain(&prepared, &query, color),
        });
    }
    if args.show_type {
        return emit(&schema::type_text(&workspace.session, prepared.ty(), color));
    }
    execute(&args, &workspace, &prepared, color)?;
    // A followed query says it as it goes.
    if !args.follow {
        keep::SetAside::default().say(prepared.set_aside());
    }
    if args.time {
        let ms = |d: Duration| d.as_secs_f64() * 1000.0;
        eprintln!(
            "time: open {:.1} ms, plan {:.1} ms, run {:.1} ms",
            ms(workspace.opening),
            ms(planned.saturating_sub(workspace.opening)),
            ms(start.elapsed() - planned),
        );
    }
    Ok(())
}

fn schema(args: &Args, color: Paint) -> Result<()> {
    let mut workspace = Workspace::new(args)?;
    // With inputs, only they are shown; without, all there is.
    let (failures, only) = match args.inputs.is_empty() {
        true => (workspace.open_all(), Vec::new()),
        false => (workspace.link_inputs(), workspace.bound.clone()),
    };
    let text = schema::describe(&workspace.session, &only, color)?;
    if text.is_empty() && failures.is_empty() {
        return Err(Failure::wrong(
            "nothing to show: name an input, as nq schema . , or write an nq.yaml",
        ));
    }
    emit(&text)?;
    match failures.into_iter().reduce(|mut all, next| {
        all.message.push_str("\nerror: ");
        all.message.push_str(&next.message);
        all
    }) {
        Some(failure) => Err(failure),
        None => Ok(()),
    }
}

fn execute(args: &Args, workspace: &Workspace, prepared: &Prepared, color: Paint) -> Result<()> {
    let run = Run::new();
    if args.follow {
        interrupt_following(&run);
        return follow::follow(args, workspace, prepared, color, &run);
    }
    if let Some(output) = &args.output {
        interrupt(&run);
        let written = write::write(workspace, prepared, args, output, &run).map_err(|failure| {
            match run.is_cancelled() {
                true => Failure {
                    code: 130,
                    message: String::new(),
                    cause: None,
                },
                false => failure,
            }
        })?;
        if let Some(to) = written.to {
            let rows = if written.rows == 1 { "row" } else { "rows" };
            eprintln!("wrote {} {rows} to {}", written.rows, redact(&to));
        }
        return Ok(());
    }
    let format = args.format.unwrap_or(Format::Json);
    output::print(&workspace.session, prepared, format, color, &run)
}
