//! A followed query kept current in a place: `--follow -o`, `-t changes` and
//! the views of `nq run`.

use std::io::Write;
use std::sync::Arc;
use std::time::Duration;

use nql::change::Held;
use nql::package::{
    redact, Cause, Counts, Options, Package, PackageError, Replica, Rewritten, Run, Shape, Written,
};
use nql::session::{Keeping, Moved, Prepared};
use nql::types::value::{Object, Value};

use crate::failure::{Failure, Result, RUNNING};
use crate::state::State;

/// How long a step is waited for, and so how late a file held back is written.
const WAIT: Duration = Duration::from_millis(100);
/// How often a file is written again where `every` does not say.
pub const EVERY: Duration = Duration::from_secs(1);

/// What `every` says: a time, or `commit`.
pub enum Every {
    Time(Duration),
    Commit,
}

impl Every {
    pub fn parse(text: &str) -> Option<Every> {
        match text {
            "commit" => Some(Every::Commit),
            time => duration(time).map(Every::Time),
        }
    }

    /// The time, where it says one, and whether it says `commit`.
    pub fn split(every: Option<Every>) -> (Option<Duration>, bool) {
        match every {
            Some(Every::Time(time)) => (Some(time), false),
            Some(Every::Commit) => (None, true),
            None => (None, false),
        }
    }
}

/// `500ms`, `1s`, `5m`, `2h`.
pub fn duration(text: &str) -> Option<Duration> {
    let digits = text.len() - text.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let (count, unit) = text.split_at(digits);
    let millis = match unit {
        "ms" => 1,
        "s" => 1_000,
        "m" => 60_000,
        "h" => 3_600_000,
        _ => return None,
    };
    let millis = count.parse::<u64>().ok()?.checked_mul(millis)?;
    Some(Duration::from_millis(millis))
}

/// A place a followed query's result is kept.
pub struct Keeper {
    replica: Box<dyn Replica>,
    /// What one of the rows its `finish` counts is.
    unit: &'static str,
    /// How often a file written whole is written again, and with a state the
    /// least time between two commits.
    every: Option<Duration>,
    /// Where a restart goes on from.
    pub state: Option<State>,
    /// Forget the state and start over.
    pub rebuild: bool,
    /// `every: commit`: each commit of a source is passed on by itself.
    pub each_commit: bool,
    /// The name the view reads its sources as.
    pub reader: Option<String>,
    /// What the sources are, for the state.
    pub facts: Vec<(String, String)>,
}

/// A replica's failure; a closed pipe is the normal end.
fn quiet(mut failure: Failure) -> Failure {
    if failure.message.contains("Broken pipe") {
        (failure.code, failure.message) = (0, String::new());
    }
    failure
}

fn failed(error: PackageError) -> Failure {
    quiet(Failure::from(error))
}

impl Keeper {
    /// The replica of `package`; where it only writes, a file written again
    /// whole, at most `every` so often. A file of lines is appended to only
    /// where `rows` only come.
    pub fn new(
        package: Arc<dyn Package>,
        options: Options,
        every: Option<Duration>,
        rows: bool,
    ) -> Result<Keeper> {
        let manifest = package.manifest();
        let name = manifest.name.as_str();
        let unit = match name {
            "changes" => "message",
            _ => "row",
        };
        let none = format!("package '{name}' does not keep values current");
        let replica = match package.keep(options.clone()) {
            // A result that changes is a file written whole.
            Ok(_) if name == "json" && !rows => None,
            Ok(replica) => Some(replica),
            Err(error) if *error.0 == *none => None,
            Err(error) => return Err(failed(error)),
        };
        let replica = match replica {
            Some(replica) => replica,
            None => {
                // Its options are checked now.
                package.create(options.clone())?.abort();
                let create = move || package.create(options.clone());
                Box::new(Rewritten::new(create, every.unwrap_or(EVERY)))
            }
        };
        Ok(Keeper {
            replica,
            unit,
            every,
            state: None,
            rebuild: false,
            each_commit: false,
            reader: None,
            facts: Vec::new(),
        })
    }

    /// What the place takes for itself.
    pub fn claims(&self) -> Vec<String> {
        self.replica.claims()
    }

    /// The line that says what was written.
    fn said(unit: &str, written: Written) -> Option<String> {
        let Written { rows, to } = written;
        let s = if rows == 1 { "" } else { "s" };
        to.map(|to| format!("wrote {rows} {unit}{s} to {to}"))
    }
}

/// `1204` as `1,204`.
fn counted(count: usize) -> String {
    let digits = count.to_string();
    let mut out = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// Which errors of the result have been said.
#[derive(Default)]
pub struct Said(Option<String>, bool);

impl Said {
    /// What is new after a step: an error, or that there is none any more.
    pub fn news(&mut self, moved: &Moved) -> Option<Option<&str>> {
        // Only a step says anything of the result.
        moved.positions.as_ref()?;
        let now = moved.error.as_ref().map(|error| error.message.clone());
        if now == self.0 {
            return None;
        }
        self.0 = now;
        Some(self.0.as_deref())
    }

    /// The final rows a step left out for their errors, a line for each.
    pub fn left_out(&mut self, moved: &Moved, line: impl Fn(&str) -> String) {
        for error in &moved.left_out {
            say(line(&format!("a row was left out: {error}")));
            self.1 = true;
        }
    }

    /// Following ends: a result that is still an error, or lacks rows, failed.
    pub fn outcome(&self) -> Result<()> {
        match (&self.0, self.1) {
            (None, false) => Ok(()),
            _ => Err(Failure {
                code: RUNNING,
                message: String::new(),
                cause: None,
            }),
        }
    }
}

/// A line on standard error, without the secrets in it.
pub fn say(line: String) {
    // Standard error closed is no reason to stop.
    let _ = writeln!(std::io::stderr(), "{}", redact(&line));
}

/// `set aside 2 rows late, 1 row seen before`; None where nothing was.
pub fn set_aside(counts: &Counts) -> Option<String> {
    let rows = |n: u64| if n == 1 { "row" } else { "rows" };
    let parts = [
        (counts.late, "late"),
        (counts.ahead, "ahead of the clock"),
        (counts.untimed, "without an event time"),
        (counts.copies, "seen before"),
    ];
    let parts: Vec<String> = parts
        .iter()
        .filter(|(count, _)| *count > 0)
        .map(|&(count, why)| {
            let shown = counted(usize::try_from(count).unwrap_or(usize::MAX));
            format!("{shown} {} {why}", rows(count))
        })
        .collect();
    (!parts.is_empty()).then(|| format!("set aside {}", parts.join(", ")))
}

/// Says on standard error what sources set aside, where that changed since
/// `said`.
#[derive(Default)]
pub struct SetAside(Vec<(String, Counts)>);

impl SetAside {
    pub fn say(&mut self, now: Vec<(String, Counts)>) {
        for (name, counts) in &now {
            if self.0.iter().any(|(n, c)| n == name && c == counts) {
                continue;
            }
            if let Some(said) = set_aside(counts) {
                say(format!("{name}: {said}"));
            }
        }
        self.0 = now;
    }
}

/// What the one who keeps a view hears of it while it is kept.
#[derive(Default)]
pub struct Life<'a> {
    /// Following began: a failure from here on may pass.
    pub started: bool,
    /// The state and the place have been written.
    pub committed: bool,
    /// Called each time it is up to date again.
    pub up: Option<&'a mut dyn FnMut()>,
}

/// `failure`, with how to go on where only starting over helps.
fn hinted(mut failure: Failure) -> Failure {
    let helps = failure.cause == Some(Cause::StartOver);
    if helps && !failure.message.contains("--rebuild") {
        failure.message.push_str("\n--rebuild starts it over");
    }
    failure
}

/// Keeps the result of `prepared` in `keeper` until its sources end or `run`
/// is cancelled; with `once`, until they have caught up. A `view`'s name
/// starts its lines, and says when it is up to date.
pub fn keep(
    prepared: &Prepared,
    keeper: Keeper,
    run: &Run,
    once: bool,
    view: Option<&str>,
    final_rows: bool,
    life: &mut Life,
) -> Result<()> {
    let line = |text: &str| match view {
        Some(view) => format!("{view}: {text}"),
        None => format!("error: {text}"),
    };
    let wrote = |written: Option<Written>, unit: &str| {
        if let Some(written) = written.and_then(|w| Keeper::said(unit, w)) {
            say(match view {
                Some(view) => format!("{view}: {written}"),
                None => written,
            });
        }
    };
    let up_to_date = |rows: Option<usize>| {
        let Some(view) = view else {
            return;
        };
        say(match rows {
            Some(rows) => {
                let s = if rows == 1 { "" } else { "s" };
                format!("{view}: {} row{s}, up to date", counted(rows))
            }
            None => format!("{view}: up to date"),
        });
    };

    let Keeper {
        mut replica,
        unit,
        every,
        state,
        rebuild,
        each_commit,
        facts,
        reader,
    } = keeper;

    if rebuild {
        replica.rebuild();
    }

    // A query that reads nothing that changes is written once.
    if !prepared.can_change() {
        let value = Held::new(prepared.run_in(run.clone())?, prepared.ty());
        let shape = Shape {
            ty: prepared.ty().clone(),
            // A value read once names its rows by nothing of theirs.
            key: None,
            grows: false,
        };
        replica.begin(&shape).map_err(failed)?;
        let at = Value::Object(Arc::new(Object::from_pairs::<&str>([])));
        replica.reset(&value, &at).map_err(failed)?;
        up_to_date(match value {
            Held::List(rows) => Some(rows.len()),
            _ => None,
        });
        wrote(Some(replica.finish().map_err(failed)?), unit);
        return Ok(());
    }

    let mut keeping = Keeping::new(replica);
    keeping.each_commit = each_commit;
    keeping.final_rows = final_rows;
    keeping.reader = reader;
    let mut lock = None;
    if let Some(state) = state {
        (keeping.state, lock) = (Some(state.store), state.lock);
        (keeping.every, keeping.rebuild) = (every.unwrap_or_default(), rebuild);
        keeping.options = facts;
    }
    let mut kept = prepared
        .keep(run.clone(), keeping)
        .map_err(|error| hinted(quiet(Failure::from(error))))?;
    life.started = true;
    let mut said = Said::default();
    let (mut started, mut told) = (false, false);
    let mut aside = SetAside::default();
    loop {
        let moved = match kept.next(WAIT) {
            Ok(moved) => moved,
            Err(_) if run.is_cancelled() => break,
            Err(error) => {
                // What was taken before is written where it can be; why it
                // failed is what counts.
                if let Ok(written) = kept.finish() {
                    wrote(written, unit);
                }
                return Err(hinted(quiet(error.into())));
            }
        };
        started |= moved.positions.is_some();
        life.committed |= kept.committed();
        said.left_out(&moved, line);
        match said.news(&moved) {
            Some(Some(error)) => {
                say(line(error));
                told = false;
            }
            // Said again below that it is up to date.
            Some(None) => told = false,
            None => {}
        }
        if moved.caught_up {
            aside.say(prepared.set_aside());
        }
        if started && moved.caught_up && !told && said.0.is_none() {
            up_to_date(kept.rows());
            told = true;
        }
        // Following again, whatever the result holds.
        if started && moved.caught_up {
            if let Some(up) = &mut life.up {
                up();
            }
        }
        // An error that can never go ends the following.
        let failed = said.0.is_some() && kept.errors_stay();
        if failed {
            let stopped = "stopped: rows only come, so this error stays: put the input right, \
                           or leave the row out in the query, then nq run --rebuild";
            say(match view {
                Some(view) => format!("{view}: {stopped}"),
                None => stopped.to_string(),
            });
        }
        if moved.ended || failed || (once && started && moved.caught_up) {
            break;
        }
    }
    aside.say(prepared.set_aside());
    wrote(
        kept.finish().map_err(|error| hinted(quiet(error.into())))?,
        unit,
    );
    drop(lock);
    said.outcome()
}
