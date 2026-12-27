//! A view kept by `nq run`, started again after a failure that may pass: from
//! its state, as a new `nq run` would, later each time. What it failed of is
//! kept beside `nq.yaml` for `nq status`.

use std::any::Any;
use std::fs::{self, File};
use std::io::Write as _;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use nql::package::{redact, Cause, Run};

use crate::args::Args;
use crate::config::Config;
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
/// again, nor another writer, which it would fight. What does not answer may
/// answer later, also where it never did.
fn passes(failure: &Failure, started: bool) -> bool {
    let refused = matches!(failure.cause, Some(Cause::Refused | Cause::StartOver));
    let away = failure.cause == Some(Cause::Away);
    busy(failure) || away || (started && failure.code == SOURCE && !refused)
}

/// Where what a view failed of is kept: one file for each view's name.
fn marker(workspace: &Workspace, view: &str) -> Option<PathBuf> {
    let config = workspace.config.as_ref()?;
    let name: String = view
        .bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' => char::from(b).to_string(),
            _ => format!("%{b:02x}"),
        })
        .collect();
    Some(config.directory.join(".nq/failed").join(name))
}

/// What `nq status` says of a view that failed; None for one that has not.
pub fn failed(workspace: &Workspace, view: &str) -> Option<String> {
    let path = marker(workspace, view)?;
    let text = fs::read_to_string(&path).ok()?;
    // Who is still trying holds the file.
    let tried = File::open(&path).is_ok_and(|file| file.try_lock_shared().is_err());
    let left = text.starts_with(TRYING) && !tried;
    Some(match left {
        true => format!("no nq run keeps it now; when the last one ended it was {text}"),
        false => text,
    })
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

/// How the marker of a view that is being tried again starts.
const TRYING: &str = "failing, and trying again";

/// Writes what the view failed of; the file, held while it is kept open.
fn mark(path: Option<&PathBuf>, how: &str, failure: &Failure) -> Option<File> {
    let path = path?;
    let text = format!("{how}: {}\n", redact(&failure.message));
    // Where `nq.yaml`'s directory is gone, nothing is made anew for this.
    let directory = path.ancestors().nth(3)?;
    let directory = match directory.as_os_str().is_empty() {
        true => Path::new("."),
        false => directory,
    };
    if !directory.is_dir() {
        return None;
    }
    // A view goes on whether or not this can be written.
    fs::create_dir_all(path.parent()?).ok()?;
    let mut file = File::create(path).ok()?;
    file.write_all(text.as_bytes()).ok()?;
    let _ = file.lock();
    Some(file)
}

/// Keeps one view: its exit code.
fn attempt(args: &Args, ready: Job, cancel: &Run, life: &mut Life) -> Result<()> {
    let Job {
        once_only: _,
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

/// Keeps the view of `first` until it ends for good; its exit code. A start
/// after a failure is by `config`, as `nq run` read it.
pub fn live(args: &Args, config: Option<Config>, first: Job, cancel: &Run) -> u8 {
    let name = first.name.clone();
    let once_only = first.once_only.clone();
    let path = Workspace::of(args, config.clone())
        .ok()
        .and_then(|workspace| marker(&workspace, &name));
    let directory = config.as_ref().map(|config| config.directory.clone());
    let mut ready = Some(first);
    // Whether it ever started and has committed, and is now failed.
    let (mut started, mut committed, mut failing) = (false, false, false);
    let mut pause = SOON;
    // The marker, held while the view is tried again.
    let mut held = None;
    loop {
        // Once the new state holds something, a start goes on from it.
        let rebuild = args.rebuild && !committed;
        let mut up = || {
            if failing {
                say(format!("{name}: back"));
                if let Some(path) = &path {
                    let _ = fs::remove_file(path);
                }
            }
            (failing, pause) = (false, SOON);
        };
        let mut life = Life {
            started: false,
            committed: false,
            up: Some(&mut up),
        };
        // What the sources are opened with lives as long as the view reads.
        let mut workspace = None;
        let again = match ready.take() {
            Some(job) => Ok(job),
            None => guarded(|| {
                let new = workspace.insert(Workspace::of(args, config.clone())?);
                job(new, &name, rebuild)
            }),
        };
        let outcome = guarded(|| again.and_then(|job| attempt(args, job, cancel, &mut life)));
        started |= life.started;
        committed |= life.committed;
        let Err(mut failure) = outcome else {
            return 0;
        };
        if cancel.is_cancelled() {
            return report(&name, &failure);
        }

        // With `--once` only what ends by itself is waited for.
        let mut wait = passes(&failure, started) && (!args.once || busy(&failure));
        if let Some(source) = once_only.as_ref().filter(|_| wait) {
            wait = false;
            let kept = format!(
                "\n'{source}' is standard input or a pipe, which cannot be read again: the view \
                 has stopped, and what was written stays"
            );
            failure.message.push_str(&kept);
        }
        if directory
            .as_ref()
            .is_some_and(|d| !d.as_os_str().is_empty() && !d.is_dir())
        {
            wait = false;
            failure
                .message
                .push_str("\nthe directory of nq.yaml is gone: the view has stopped");
        }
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
        drop(held.take());
        held = mark(path.as_ref(), TRYING, &failure);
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
