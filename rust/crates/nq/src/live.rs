//! A view kept by `nq run`, started again after a failure that may pass: from
//! its state, as a new `nq run` would, later each time. What it failed of is
//! kept beside `nq.yaml` for `nq status`.

use std::any::Any;
use std::fs;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

use nql::package::{redact, Cause, Run};

use crate::args::Args;
use crate::failure::{Failure, Result, RUNNING, SOURCE};
use crate::keep::{keep, say, Life};
use crate::views::{job, report, Job};
use crate::workspace::Workspace;

/// The first wait before a view starts again, and the longest.
const SOON: Duration = Duration::from_secs(1);
const LONGEST: Duration = Duration::from_secs(60);

/// Runs `work`, which is one view's: a panic in it fails that view and no
/// other, and is not tried again.
pub fn guarded<T>(work: impl FnOnce() -> Result<T>) -> Result<T> {
    catch_unwind(AssertUnwindSafe(work)).unwrap_or_else(|panic| Err(bug(panic.as_ref())))
}

fn bug(panic: &(dyn Any + Send)) -> Failure {
    let text = panic.downcast_ref::<String>().map(String::as_str);
    let text = text.or_else(|| panic.downcast_ref::<&str>().copied());
    Failure {
        code: RUNNING,
        message: format!(
            "a bug in nq stopped this view: {}",
            redact(text.unwrap_or("it panicked"))
        ),
        cause: None,
    }
}

/// Whether someone else's write is what stood in the way, which ends by itself
/// whenever it happens.
fn busy(failure: &Failure) -> bool {
    failure.cause == Some(Cause::Busy)
}

/// Whether waiting may mend `failure` of a view that had `started`: a source
/// or a place that failed, and not a refusal, which a new start would meet
/// again, nor another writer, which it would fight.
fn passes(failure: &Failure, started: bool) -> bool {
    let refused = matches!(failure.cause, Some(Cause::Refused | Cause::StartOver));
    busy(failure) || (started && failure.code == SOURCE && !refused)
}

/// Where what a view failed of is kept.
fn marker(workspace: &Workspace, view: &str) -> Option<PathBuf> {
    let config = workspace.config.as_ref()?;
    let name: String = view
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '_' })
        .collect();
    Some(config.directory.join(".nq/failed").join(name))
}

/// What `nq status` says of a view that failed; None for one that has not.
pub fn failed(workspace: &Workspace, view: &str) -> Option<String> {
    fs::read_to_string(marker(workspace, view)?).ok()
}

/// Forgets that the view failed.
pub fn cleared(workspace: &Workspace, view: &str) {
    if let Some(path) = marker(workspace, view) {
        if fs::remove_file(&path).is_ok() {
            // With the directories, once empty.
            for directory in path.ancestors().skip(1).take(2) {
                let _ = fs::remove_dir(directory);
            }
        }
    }
}

fn mark(path: Option<&PathBuf>, how: &str, failure: &Failure) {
    let Some(path) = path else {
        return;
    };
    let text = format!("{how}: {}\n", redact(&failure.message));
    // A view goes on whether or not this can be written.
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(path, text);
}

/// Keeps one view: its exit code.
fn attempt(args: &Args, ready: Job, cancel: &Run, life: &mut Life) -> Result<()> {
    let Job {
        name,
        prepared,
        keeper,
        at: _,
        final_rows,
    } = ready;
    keep(
        &prepared,
        keeper,
        cancel,
        args.once,
        Some(&name),
        final_rows,
        life,
    )
}

/// Keeps the view of `first` until it ends for good; its exit code.
pub fn live(args: &Args, first: Job, cancel: &Run) -> u8 {
    let name = first.name.clone();
    let path = Workspace::new(args)
        .ok()
        .and_then(|workspace| marker(&workspace, &name));
    let mut ready = Some(first);
    // Whether it ever started, has been up to date, and is now failed.
    let (mut started, mut been_up, mut failing) = (false, false, false);
    let mut pause = SOON;
    loop {
        let rebuild = args.rebuild && !been_up;
        let mut up = || {
            if failing {
                say(format!("{name}: back"));
                if let Some(path) = &path {
                    let _ = fs::remove_file(path);
                }
            }
            (been_up, failing, pause) = (true, false, SOON);
        };
        let mut life = Life {
            started: false,
            up: Some(&mut up),
        };
        // What the sources are opened with lives as long as the view reads.
        let mut workspace = None;
        let again = match ready.take() {
            Some(job) => Ok(job),
            None => guarded(|| {
                let new = workspace.insert(Workspace::new(args)?);
                job(new, &name, rebuild)
            }),
        };
        let outcome = guarded(|| again.and_then(|job| attempt(args, job, cancel, &mut life)));
        started |= life.started;
        let Err(failure) = outcome else {
            return 0;
        };
        if cancel.is_cancelled() {
            return report(&name, &failure);
        }
        // With `--once` only what ends by itself is waited for.
        let wait = passes(&failure, started) && (!args.once || busy(&failure));
        if !wait {
            if !args.once && !failure.message.is_empty() {
                mark(path.as_ref(), "stopped", &failure);
            }
            return report(&name, &failure);
        }
        if !failing {
            failing = true;
            say(format!(
                "{name}: {}\n{name}: trying again, after 1 s and then less often",
                failure.message
            ));
        }
        mark(path.as_ref(), "failing, and trying again", &failure);
        let until = Instant::now() + pause;
        while Instant::now() < until {
            if cancel.is_cancelled() {
                return SOURCE;
            }
            thread::sleep(Duration::from_millis(50));
        }
        pause = (pause * 2).min(LONGEST);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panic_fails_its_view() {
        let failure = guarded::<()>(|| panic!("no rule")).unwrap_err();
        assert_eq!(failure.code, RUNNING);
        assert_eq!(failure.message, "a bug in nq stopped this view: no rule");
        assert!(!passes(&failure, true));
    }
}
