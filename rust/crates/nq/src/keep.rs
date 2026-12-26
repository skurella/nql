//! A followed query kept current in a place: `--follow -o`, `-t changes` and
//! the views of `nq run`.

use std::io::Write;
use std::sync::Arc;
use std::time::Duration;

use nql::change::{Change, Entry, Held};
use nql::package::{
    Counts, Options, Package, PackageError, Replica, Rewritten, Run, Shape, Written,
};
use nql::session::{Moved, Prepared};
use nql::types::value::{Object, Value};

use crate::failure::{Failure, Result, RUNNING};

/// How long a step is waited for, and so how late a file held back is written.
const WAIT: Duration = Duration::from_millis(100);
/// How often a file is written again where `every` does not say.
pub const EVERY: Duration = Duration::from_secs(1);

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
    /// A value has been given.
    given: bool,
}

/// A replica's failure; a closed pipe is the normal end.
fn failed(error: PackageError) -> Failure {
    let mut failure = Failure::from(error);
    if failure.message.contains("Broken pipe") {
        (failure.code, failure.message) = (0, String::new());
    }
    failure
}

impl Keeper {
    /// The replica of `package`; where it only writes, a file written again
    /// whole, at most `every` so often.
    pub fn new(package: Arc<dyn Package>, options: Options, every: Duration) -> Result<Keeper> {
        let manifest = package.manifest();
        let unit = match manifest.name.as_str() {
            "changes" => "message",
            _ => "row",
        };
        let none = format!(
            "package '{}' does not keep values current",
            manifest.name.as_str()
        );
        let replica = match package.keep(options.clone()) {
            Ok(replica) => replica,
            Err(error) if error.0 == none => {
                // Its options are checked now.
                package.create(options.clone())?.abort();
                let create = move || package.create(options.clone());
                Box::new(Rewritten::new(create, every))
            }
            Err(error) => return Err(failed(error)),
        };
        Ok(Keeper {
            replica,
            unit,
            given: false,
        })
    }

    /// What the place takes for itself.
    pub fn claims(&self) -> Vec<String> {
        self.replica.claims()
    }

    fn begin(&mut self, shape: &Shape) -> Result<()> {
        // What it holds already is replaced: nothing is saved to go on from.
        self.replica.begin(shape).map_err(failed)?;
        Ok(())
    }

    /// Passes on a step; whether the replica is now at its positions.
    fn take(&mut self, moved: &Moved) -> Result<bool> {
        let at = moved.positions.as_ref().filter(|_| moved.error.is_none());
        if let Some(at) = at {
            self.replica.at_time(moved.time);
            match &moved.change {
                Some(Change::Set(value)) if !self.given => {
                    self.replica.reset(value, at).map_err(failed)?;
                    self.given = true;
                }
                change if self.given => {
                    self.replica.apply(change.as_ref(), at).map_err(failed)?;
                }
                _ => {}
            }
        }
        self.replica.idle().map_err(failed)?;
        Ok(at.is_some() && self.given)
    }

    /// Writes what is held back; the line that says what was written.
    fn finish(mut self) -> Result<Option<String>> {
        if !self.given {
            return Ok(None);
        }
        let Written { rows, to } = self.replica.finish().map_err(failed)?;
        let unit = self.unit;
        let s = if rows == 1 { "" } else { "s" };
        Ok(to.map(|to| format!("wrote {rows} {unit}{s} to {to}")))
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
pub struct Said(Option<String>);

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

    /// Following ends: a result that is still an error failed.
    pub fn outcome(&self) -> Result<()> {
        match self.0 {
            Some(_) => Err(Failure {
                code: RUNNING,
                message: String::new(),
            }),
            None => Ok(()),
        }
    }
}

/// A line on standard error.
fn say(line: String) {
    // Standard error closed is no reason to stop.
    let _ = writeln!(std::io::stderr(), "{line}");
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
            let rows = |n: u64| if n == 1 { "row" } else { "rows" };
            let parts = [
                (counts.late, "late"),
                (counts.ahead, "ahead of the clock"),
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
            if !parts.is_empty() {
                say(format!("{name}: set aside {}", parts.join(", ")));
            }
        }
        self.0 = now;
    }
}

/// Keeps the result of `prepared` in `keeper` until its sources end or `run`
/// is cancelled; with `once`, until they have caught up. A `view`'s name
/// starts its lines, and says when it is up to date.
pub fn keep(
    prepared: &Prepared,
    mut keeper: Keeper,
    run: &Run,
    once: bool,
    view: Option<&str>,
) -> Result<()> {
    let line = |text: &str| match view {
        Some(view) => format!("{view}: {text}"),
        None => format!("error: {text}"),
    };
    let done = |keeper: Keeper| -> Result<()> {
        if let Some(written) = keeper.finish()? {
            say(match view {
                Some(view) => format!("{view}: {written}"),
                None => written,
            });
        }
        Ok(())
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

    // A query that reads nothing that changes is written once.
    if !prepared.can_change() {
        let value = Held::new(prepared.run_in(run.clone())?, prepared.ty());
        keeper.begin(&Shape {
            ty: prepared.ty().clone(),
            key: None,
            grows: false,
        })?;
        keeper.take(&Moved {
            change: Some(Change::Set(value.clone())),
            positions: Some(Value::Object(Arc::new(Object::from_pairs::<&str>([])))),
            ..Moved::default()
        })?;
        up_to_date(match value {
            Held::List(rows) => Some(rows.len()),
            _ => None,
        });
        return done(keeper);
    }

    let mut following = prepared.follow_replica(run.clone())?;
    keeper.begin(following.shape())?;
    let mut said = Said::default();
    let (mut started, mut told) = (false, false);
    let mut aside = SetAside::default();
    // The rows of a result that is a list, counted from its changes.
    let mut rows = None;
    loop {
        let moved = match following.next(WAIT) {
            Ok(moved) => moved,
            Err(_) if run.is_cancelled() => break,
            Err(error) => {
                done(keeper)?;
                return Err(error.into());
            }
        };
        started |= moved.positions.is_some();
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
        if let Some(change) = &moved.change {
            rows = count(rows, change);
        }
        if keeper.take(&moved)? {
            following.stored();
        }
        if started && moved.caught_up && !told && said.0.is_none() {
            up_to_date(rows);
            told = true;
        }
        if moved.ended || (once && started && moved.caught_up) {
            break;
        }
    }
    aside.say(prepared.set_aside());
    done(keeper)?;
    said.outcome()
}

/// How many rows a list of `rows` has after `change`; None for no list.
fn count(rows: Option<usize>, change: &Change) -> Option<usize> {
    match change {
        Change::Set(Held::List(all)) => Some(all.len()),
        Change::List(list) => {
            let entries = list.entries().iter();
            let count = entries.fold(rows?, |count, (_, entry)| match entry {
                Entry::Insert { .. } => count + 1,
                Entry::Remove => count - 1,
                Entry::Update { .. } => count,
            });
            Some(count)
        }
        _ => None,
    }
}
