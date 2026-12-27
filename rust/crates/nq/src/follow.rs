//! `--follow`: a query kept current on standard output, or in the place `-o`
//! names.

use std::io::{self, IsTerminal};
use std::time::{Duration, Instant};

use nql::change::{apply, Held};
use nql::package::{expand_environment, redact};
use nql::package::{Options, Run};
use nql::session::{Prepared, NOTHING_TO_FOLLOW};

use crate::args::{Args, Format};
use crate::config::Place;
use crate::failure::{Failure, Result};
use crate::inputs;
use crate::inputs::Target;
use crate::keep::{keep, Every, Keeper, Life, Said, SetAside};
use crate::layout::Paint;
use crate::output;
use crate::places;
use crate::screen::{fit, Screen};
use crate::state;
use crate::workspace::Workspace;
use crate::write;

/// The least time between two drawings of a table.
const FRAME: Duration = Duration::from_millis(100);

/// Where `-o`, or `-t changes`, keeps the result.
fn place(workspace: &Workspace, args: &Args) -> Result<Option<Target>> {
    let changes = args.format == Some(Format::Changes);
    let standard = || Target {
        package: "changes".to_string(),
        options: Options::new(),
    };
    match args.output.as_deref() {
        None => Ok(changes.then(standard)),
        Some("-") if changes => Ok(Some(standard())),
        Some("-" | "json" | "ndjson" | "table" | "raw" | "changes") => Err(Failure::wrong(
            "-o names a file or a sink; on standard output --follow takes -t changes",
        )),
        Some(output) => write::target(workspace, args, output).map(Some),
    }
}

/// A result kept in a file that the query reads would replace what it reads.
fn refuse_own_input(workspace: &Workspace, args: &Args, kept: &Target) -> Result<()> {
    let Some(kept) = places::at(kept) else {
        return Ok(());
    };
    for input in &args.inputs {
        let location = expand_environment(&input.location)?;
        let target = inputs::target(&workspace.session, None, &location, &input.options)?;
        // A database read and a table written are two things.
        if places::at(&target).as_ref() == Some(&kept) {
            return Err(Failure::wrong(format!(
                "{}: the query reads the place it is kept in",
                redact(&location)
            )));
        }
    }
    Ok(())
}

pub fn follow(
    args: &Args,
    workspace: &Workspace,
    prepared: &Prepared,
    paint: Paint,
    run: &Run,
) -> Result<()> {
    if !prepared.can_change() {
        return Err(Failure::wrong(NOTHING_TO_FOLLOW));
    }
    if let Some(target) = place(workspace, args)? {
        refuse_own_input(workspace, args, &target)?;
        let every = match &args.every {
            Some(text) => Some(Every::parse(text).ok_or_else(|| {
                Failure::wrong(format!("--every takes a time, as 1s, or commit: '{text}'"))
            })?),
            None => None,
        };
        let (every, each_commit) = Every::split(every);
        let package = write::package(workspace, &target)?;
        let rows = args.final_rows || prepared.rows_only_come();
        let mut keeper = Keeper::new(package, target.options, every, rows)?;
        keeper.each_commit = each_commit;
        if let Some(place) = &args.state {
            // From the command line, so from here and not from `nq.yaml`.
            let place = match std::path::absolute(place) {
                Ok(path) if !place.contains("://") => path.display().to_string(),
                _ => place.clone(),
            };
            let place = Place::Location(place);
            keeper.state = Some(state::open(workspace, &place, "--state", 0, "follow")?);
            let query = args.query.as_deref().unwrap_or_default();
            keeper.facts = state::source_facts(workspace, query);
            keeper.rebuild = args.rebuild;
            keeper.reader = Some("follow".to_string());
        }
        let life = &mut Life::default();
        return keep(prepared, keeper, run, false, None, args.final_rows, life);
    }

    if args.final_rows {
        match args.format {
            None | Some(Format::Ndjson | Format::Json) => {
                return rows_as_final(prepared, false, run)
            }
            Some(Format::Raw) => return rows_as_final(prepared, true, run),
            Some(_) => {
                return Err(Failure::wrong(
                    "--final writes its rows as NDJSON or raw, or with -t changes or -o PLACE",
                ))
            }
        }
    }

    // Rows that only come are passed on, and nothing is held.
    let rows = matches!(
        args.format,
        None | Some(Format::Ndjson | Format::Raw | Format::Json)
    );
    if rows && prepared.rows_only_come() {
        let format = args.format.unwrap_or(Format::Ndjson);
        let mut following = prepared.follow_replica(run.clone())?;
        let printed = output::print_followed(prepared, &mut following, format, paint);
        SetAside::default().say(prepared.set_aside());
        return match printed {
            // Ctrl-C is how following ends.
            Err(_) if run.is_cancelled() => Ok(()),
            other => other,
        };
    }

    let table = matches!(args.format, None | Some(Format::Table));
    if table && io::stdout().is_terminal() {
        return redraw(prepared, paint, run);
    }
    Err(Failure::wrong(match args.format {
        Some(Format::Table) => {
            "a table that is drawn again needs a terminal: -t changes writes the changes \
             of the result, -o PLACE keeps a place current"
        }
        None => {
            "the result changes, so it cannot go to a pipe as rows: -t changes writes its \
             changes, -o PLACE keeps a place current"
        }
        Some(_) => {
            "the result changes, so it cannot be written as rows: on a terminal it is a \
             table, -t changes writes its changes, -o PLACE keeps a place current"
        }
    }))
}

/// Each row on standard output as it becomes final.
fn rows_as_final(prepared: &Prepared, raw: bool, run: &Run) -> Result<()> {
    let mut following = prepared.follow_final(run.clone())?;
    let mut out = io::stdout().lock();
    let mut said = Said::default();
    let failure = loop {
        let moved = match following.next(FRAME) {
            Ok(moved) => moved,
            Err(_) if run.is_cancelled() => break None,
            Err(error) => break Some(error),
        };
        if let Some(change) = &moved.change {
            output::came(&mut out, prepared.ty(), change, raw)?;
        }
        said.left_out(&moved, |text| format!("error: {text}"));
        if let Some(Some(error)) = said.news(&moved) {
            eprintln!("error: {error}");
        }
        if moved.ended {
            break None;
        }
    };
    SetAside::default().say(prepared.set_aside());
    let late = following.left_out();
    if late > 0 {
        eprintln!(
            "note: {late} rows came after the rows they belong to were given, and are not in them"
        );
    }
    match failure {
        Some(error) => Err(error.into()),
        None => said.outcome(),
    }
}

/// The result as a table on the terminal, drawn again as it changes, and once
/// more whole at the end.
fn redraw(prepared: &Prepared, paint: Paint, run: &Run) -> Result<()> {
    let mut following = prepared.follow_replica(run.clone())?;
    let mut screen = Screen::new(io::stdout());
    let mut said = Said::default();
    let mut shown: Option<Held> = None;
    let (mut dirty, mut drawn) = (false, Instant::now() - FRAME);
    let size = || {
        let size = terminal_size::terminal_size();
        size.map_or((80, 24), |(w, h)| (usize::from(w.0), usize::from(h.0)))
    };
    let text = |value: &Held, width: usize| {
        output::table_text(prepared.ty(), value.to_value(), paint, Some(width))
    };
    let failure = loop {
        // What is not drawn yet is drawn when its time comes.
        let wait = match dirty {
            true => FRAME.saturating_sub(drawn.elapsed()),
            false => FRAME,
        };
        let moved = match following.next(wait) {
            Ok(moved) => moved,
            Err(_) if run.is_cancelled() => break None,
            Err(error) => break Some(error),
        };
        if let Some(change) = &moved.change {
            let before = shown.unwrap_or(Held::Value(nql::types::value::Value::Null));
            let after = apply(&before, change).map_err(|e| Failure::source(e.to_string()))?;
            (shown, dirty) = (Some(after), true);
        }
        if let Some(Some(error)) = said.news(&moved) {
            screen.clear()?;
            eprintln!("error: {error}");
            dirty = shown.is_some();
            drawn = Instant::now() - FRAME;
        }
        if let Some(value) = shown.as_ref().filter(|_| dirty) {
            if drawn.elapsed() >= FRAME || moved.ended {
                let (width, height) = size();
                screen.draw(fit(&text(value, width), height, width))?;
                (dirty, drawn) = (false, Instant::now());
            }
        }
        if moved.ended {
            break None;
        }
    };
    if let Some(value) = &shown {
        screen.clear()?;
        screen.write(&text(value, size().0))?;
    }
    SetAside::default().say(prepared.set_aside());
    match failure {
        Some(error) => Err(error.into()),
        None => said.outcome(),
    }
}
