//! The clock as a source: `now: {package: clock, every: 1s}` is one
//! timestamp, the time the run started. `at` fixes it, for tests.
//!
//! `every` says how often a followed query gets a new time; a query that runs
//! once reads the clock once. A clock fixed with `at` does not change.

use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Deserialize;

use super::{
    Batches, Commit, Commits, Context, Feed, Key, Log, Manifest, Names, Options, Package,
    PackageError, Reader, Request, Result, Run, Source, TableChange, Wanted,
};
use crate::change::{Change, Held};
use crate::types::element::PrimitiveType;
use crate::types::time::{Length, Period, Timestamp};
use crate::types::ty::NqlType;
use crate::types::value::Value;

/// How often the time changes where `every` does not say.
const EVERY: Duration = Duration::from_secs(1);

/// The clock package.
pub struct Clock;

pub fn package() -> Clock {
    Clock
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ClockOptions {
    location: Option<String>,
    at: Option<String>,
    every: Option<String>,
}

impl Package for Clock {
    fn manifest(&self) -> Manifest {
        Manifest::new("clock", "The time, as a source")
            .schemes(&["clock"])
            .option(
                "every",
                "how often it moves on, as 1s or \"5 minutes\" (default 1s)",
            )
            .option("at", "a fixed time, as 2026-01-01T00:00:00Z")
    }

    fn open(&self, options: Options, _context: &Context) -> Result<Source> {
        let options: ClockOptions = options.parse()?;
        if let Some(location) = &options.location {
            if location != "clock:" {
                return Err(PackageError::new(format!(
                    "the clock is at clock:, not at {location:?}"
                )));
            }
        }
        let at = options.at.as_deref().map(fixed).transpose()?;
        let every = options.every.as_deref().map(every).transpose()?;
        let ty = NqlType::primitive(&PrimitiveType::new("timestamp"), false);
        let every = every.unwrap_or(EVERY);
        let ticks = Arc::new(Ticks { every });
        Ok(Source::new(ty, Now { at, every, ticks }))
    }
}

/// The time `at` gives: a timestamp with its offset.
fn fixed(text: &str) -> Result<Timestamp> {
    match Timestamp::parse(text) {
        Some((at, Some(_))) => Ok(at),
        _ => Err(PackageError::new(format!(
            "at: {text:?} is no time with an offset, as 2026-01-01T00:00:00Z"
        ))),
    }
}

/// `500ms`, `1s`, `5m`, `2h`, `1d`, or a length of time as `truncate` takes
/// it, `5 minutes`.
fn every(text: &str) -> Result<Duration> {
    let digits = text.len() - text.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let (count, unit) = text.split_at(digits);
    let millis = match unit {
        "ms" => Some(1),
        "s" => Some(1_000),
        "m" => Some(60_000),
        "h" => Some(3_600_000),
        "d" => Some(86_400_000),
        _ => None,
    };
    let millis = match millis {
        Some(unit) => count.parse::<u64>().ok().and_then(|n| n.checked_mul(unit)),
        None => match Period::parse(text).ok().and_then(|p| p.length()) {
            Some(Length::Seconds(n)) => u64::try_from(n).ok().and_then(|n| n.checked_mul(1_000)),
            _ => None,
        },
    };
    match millis {
        Some(millis) if millis > 0 => Ok(Duration::from_millis(millis)),
        _ => Err(PackageError::new(format!(
            "every: {text:?} is no length of time, as 1s or \"5 minutes\""
        ))),
    }
}

struct Now {
    at: Option<Timestamp>,
    every: Duration,
    ticks: Arc<Ticks>,
}

impl Reader for Now {
    fn read(&self, _keys: &[Key], _request: &Request, run: &Run) -> Result<Batches> {
        let now = match self.at {
            Some(at) => at,
            // The first read's, for every clock and every read of the run.
            None => *run.state("clock", system_time)?,
        };
        Ok(Batches::of_value(Value::Timestamp(now)))
    }

    fn feed(&self) -> Option<Feed> {
        self.at.is_none().then(|| Feed {
            log: self.ticks.clone(),
            table: "clock".to_string(),
            names: Names::Given,
            grows: false,
            appends: false,
        })
    }

    fn describe(&self, _request: &Request) -> String {
        match self.at {
            Some(at) => format!("the clock, at {}", at.format(true)),
            None => format!("the clock, every {:?}", self.every),
        }
    }
}

/// The log of a clock: the time, again each time it moves on.
struct Ticks {
    every: Duration,
}

impl Log for Ticks {
    fn open(
        &self,
        _tables: &[Wanted],
        _from: Option<&Value>,
        run: &Run,
    ) -> Result<Box<dyn Commits>> {
        Ok(Box::new(Ticking {
            every: self.every,
            due: Instant::now(),
            run: run.clone(),
        }))
    }

    fn describe(&self) -> String {
        format!("the clock, every {:?}", self.every)
    }
}

struct Ticking {
    every: Duration,
    /// When the time next moves on.
    due: Instant,
    run: Run,
}

impl Commits for Ticking {
    fn next(&mut self, wait: Duration) -> Result<Commit> {
        if self.run.is_cancelled() {
            return Err(PackageError::cancelled());
        }
        let left = self.due.saturating_duration_since(Instant::now());
        std::thread::sleep(left.min(wait));
        let now = system_time()?;
        let mut changes = Vec::new();
        if Instant::now() >= self.due {
            let time = Held::Value(Value::Timestamp(now));
            changes.push((0, TableChange::Change(Change::Set(time))));
            // Ticks missed are not made up for.
            self.due = (self.due + self.every).max(Instant::now());
        }
        Ok(Commit {
            changes,
            position: Some(Value::Int(now.secs)),
            time: Some(now),
            caught_up: true,
            ended: false,
        })
    }
}

fn system_time() -> Result<Timestamp> {
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| PackageError::new("the clock is before 1970"))?;
    let secs = i64::try_from(since.as_secs()).map_err(|_| PackageError::new("the clock is off"))?;
    Ok(Timestamp {
        secs,
        nanos: since.subsec_nanos(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(source: &Source, run: &Run) -> Value {
        let batches = source.reader.read(&[Vec::new()], &Request::default(), run);
        let mut rows: Vec<Value> = batches
            .expect("a read")
            .flat_map(|batch| batch.expect("a batch").rows().to_vec())
            .collect();
        assert_eq!(rows.len(), 1);
        rows.remove(0)
    }

    fn open(options: Options) -> Result<Source> {
        package().open(options, &Context::none())
    }

    #[test]
    fn a_run_reads_one_time() {
        let clock = open(Options::new().with("every", "1s")).expect("a clock");
        let other = open(Options::new()).expect("a clock");
        let run = Run::new();
        let first = read(&clock, &run);
        std::thread::sleep(Duration::from_millis(2));
        assert_eq!(read(&clock, &run), first);
        assert_eq!(read(&other, &run), first);
        assert_ne!(read(&clock, &Run::new()), first);
    }

    #[test]
    fn at_fixes_it() {
        let clock = open(Options::new().with("at", "2026-01-01T02:00:00+02:00")).expect("a clock");
        let (expected, _) = Timestamp::parse("2026-01-01T00:00:00Z").expect("a time");
        assert_eq!(read(&clock, &Run::new()), Value::Timestamp(expected));
    }

    #[test]
    fn options_are_checked() {
        for good in ["500ms", "1s", "5m", "2h", "1d", "5 minutes", "second"] {
            assert!(open(Options::new().with("every", good)).is_ok(), "{good}");
        }
        for bad in ["", "0s", "-1 second", "1 month", "soon", "1w"] {
            assert!(open(Options::new().with("every", bad)).is_err(), "{bad}");
        }
        assert!(open(Options::new().with("at", "2026-01-01T00:00:00")).is_err());
        assert!(open(Options::new().with("zone", "UTC")).is_err());
        assert!(open(Options::at("clock:")).is_ok());
    }
}
