//! Following: a prepared query's result kept current from the logs of its
//! sources.
//!
//! Each log is opened once, for all its tables, and read on a thread of its
//! own, so that none waits for another. [`Following::next`] takes what has
//! come as one step of the view; a commit is never split over two.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, sync_channel, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use super::commits::Table;
use super::{session_error, Error, ErrorKind, Prepared};
use crate::change::{apply, Change, Held};
use crate::maintain::{SourceChange, SourceId, View};
use crate::package::{Commit, Commits, Feed, PackageError, Positions, Run, Shape, Wanted};
use crate::plan::node::NodeKind;
use crate::plan::slots::post_order;
use crate::types::element::Kind;
use crate::types::value::{Object, Value};

/// How long a log is asked to wait before whether to go on is looked at.
const SLICE: Duration = Duration::from_millis(100);
/// The commits that wait to be taken, and the most one step takes.
const WAITING: usize = 16;
const STEP: usize = 64;

/// What a step of a followed query gave.
#[derive(Debug, Default)]
pub struct Moved {
    /// The change of the result since the last one given. The first one sets
    /// the whole value.
    pub change: Option<Change>,
    /// Where every log is now, by the name of its first source; None where no
    /// step was made.
    pub positions: Option<Positions>,
    /// Every log had nothing more.
    pub caught_up: bool,
    /// Nothing will come any more.
    pub ended: bool,
    /// The result is an error: what was given before stands.
    pub error: Option<Error>,
}

/// One open log, as far as its thread has been heard.
struct Heard {
    name: String,
    /// The sources of its tables, in the order it was opened for them.
    tables: Vec<usize>,
    position: Option<Value>,
    caught_up: bool,
    ended: bool,
    /// The first rows are all here.
    started: bool,
    /// Gone on from a saved position: what comes are changes.
    resumed: bool,
    stored: Sender<Value>,
}

/// A source without a log, in a view that was loaded: read once more.
struct Reread(SourceId);

struct Followed {
    id: SourceId,
    table: Table,
    /// The value so far, while the first rows are gathered.
    first: Held,
}

/// A query followed: its view and the logs it is fed from.
pub struct Following {
    view: View,
    shape: Shape,
    sources: Vec<Followed>,
    logs: Vec<Heard>,
    commits: Receiver<(usize, crate::package::Result<Commit>)>,
    /// Told to the threads when this is dropped.
    stop: Arc<AtomicBool>,
    run: Run,
    started: bool,
    /// One step for each commit that has changes.
    each_commit: bool,
    /// The changes of resumed logs that came before the first step.
    early: Vec<(SourceId, SourceChange)>,
    /// What the first step of a loaded view reads again.
    reread: Vec<Reread>,
}

/// What a view that was loaded goes on from.
pub(super) struct Resume {
    /// Each log's saved position, by its name.
    pub positions: Value,
}

/// Reads one log until it ends, fails or nobody listens.
fn read_log(
    index: usize,
    mut commits: Box<dyn Commits>,
    send: SyncSender<(usize, crate::package::Result<Commit>)>,
    stored: Receiver<Value>,
    stop: Arc<AtomicBool>,
) {
    let mut last: Option<(Option<Value>, bool)> = None;
    while !stop.load(Ordering::Relaxed) {
        if let Some(position) = stored.try_iter().last() {
            if let Err(error) = commits.stored(&position) {
                let _ = send.send((index, Err(error)));
                return;
            }
        }
        let commit = commits.next(SLICE);
        let (news, over) = match &commit {
            Ok(commit) => {
                let state = (commit.position.clone(), commit.caught_up);
                let news = !commit.changes.is_empty() || last.as_ref() != Some(&state);
                last = Some(state);
                (news || commit.ended, commit.ended)
            }
            Err(_) => (true, true),
        };
        if news && send.send((index, commit)).is_err() {
            return;
        }
        if over {
            return;
        }
    }
}

impl Prepared {
    /// Whether the rows of the result only come, each once and in order, so
    /// that they can be passed on holding nothing: the result is a list read
    /// batch by batch from the only source that changes, which only grows.
    pub fn rows_only_come(&self) -> bool {
        let is_list = matches!(self.ty().kind, Kind::List(_)) && !self.ty().optional;
        let Some(driver) = self.batches().rows().driver() else {
            return false;
        };
        let grows = driver.feed().is_some_and(|feed| feed.grows);
        let (plan, root) = (&self.built.plan, self.built.root);
        let others = post_order(plan, root)
            .into_iter()
            .filter_map(|node| match plan.kind(node) {
                NodeKind::Scan { key, .. } => Some(&self.catalog.get_source(key)?.reader),
                NodeKind::Link { link, .. } => Some(&link.reader),
                _ => None,
            });
        let changing: Vec<_> = others.filter(|reader| reader.feed().is_some()).collect();
        is_list && grows && changing.len() == 1
    }

    /// Whether anything the query reads can change.
    pub fn can_change(&self) -> bool {
        let (plan, root) = &self.as_built;
        post_order(plan, *root)
            .into_iter()
            .any(|node| match plan.kind(node) {
                NodeKind::Scan { key, .. } => {
                    let source = self.catalog.get_source(key);
                    source.is_some_and(|source| source.reader.feed().is_some())
                }
                NodeKind::Link { link, .. } => link.reader.feed().is_some(),
                _ => false,
            })
    }

    /// Follows the query: opens the log of every source that has one. Sources
    /// without are read once, by the first step. Cancelling `run` ends it.
    pub fn follow(&self, run: Run) -> Result<Following, Error> {
        let view = self.view()?;
        self.follow_view(view, run, None)
    }

    /// A view of the query that has not stepped.
    pub(super) fn view(&self) -> Result<View, Error> {
        let (plan, root) = &self.as_built;
        Ok(View::new(plan, *root, &self.catalog)?)
    }

    /// Follows `view`, which is of this query and, with `resume`, loaded.
    pub(super) fn follow_view(
        &self,
        view: View,
        run: Run,
        resume: Option<Resume>,
    ) -> Result<Following, Error> {
        // The sources that change, by their log.
        let mut sources = Vec::new();
        let mut logs: Vec<(String, Feed, Vec<usize>, Vec<Wanted>)> = Vec::new();
        let mut reread = Vec::new();
        for source in view.sources() {
            let Some(feed) = source.reader.feed() else {
                if resume.is_some() {
                    reread.push(Reread(source.id));
                }
                continue;
            };
            let mut table = Table::new(source.ty.clone(), feed.names.clone());
            if resume.is_some() {
                table.resume(view.source_value(source.id));
            }
            let at = sources.len();
            let wanted = Wanted {
                table: feed.table.clone(),
                fields: None,
            };
            sources.push(Followed {
                id: source.id,
                first: table.empty(),
                table,
            });
            let same = |log: &(String, Feed, Vec<usize>, Vec<Wanted>)| {
                std::ptr::addr_eq(Arc::as_ptr(&log.1.log), Arc::as_ptr(&feed.log))
            };
            match logs.iter_mut().find(|log| same(log)) {
                Some((_, _, tables, all)) => {
                    tables.push(at);
                    all.push(wanted);
                }
                None => logs.push((source.name.to_string(), feed, vec![at], vec![wanted])),
            }
        }
        if logs.is_empty() {
            return Err(session_error(
                "nothing this query reads can change: there is nothing to follow",
            ));
        }

        // A thread for each log.
        let (send, commits) = sync_channel(WAITING);
        let stop = Arc::new(AtomicBool::new(false));
        let mut heard = Vec::new();
        for (index, (name, feed, tables, wanted)) in logs.into_iter().enumerate() {
            // Without a saved position the rows are read again, and compared.
            let from = resume.as_ref().and_then(|resume| match &resume.positions {
                Value::Object(positions) => positions.get(&name),
                _ => None,
            });
            let opened = feed.log.open(&wanted, from, &run)?;
            let (resumed, position) = (from.is_some(), from.cloned());
            let (stored, asked) = channel();
            let (send, stop) = (send.clone(), stop.clone());
            thread::Builder::new()
                .name(format!("log {name}"))
                .spawn(move || read_log(index, opened, send, asked, stop))
                .map_err(|e| session_error(format!("a thread: {e}")))?;
            heard.push(Heard {
                name,
                tables,
                position,
                caught_up: false,
                ended: false,
                started: resumed,
                resumed,
                stored,
            });
        }

        let shape = Shape {
            ty: self.ty().clone(),
            key: None,
            grows: self.rows_only_come(),
        };
        Ok(Following {
            view,
            shape,
            sources,
            logs: heard,
            commits,
            stop,
            run,
            started: false,
            each_commit: false,
            early: Vec::new(),
            reread,
        })
    }
}

impl Following {
    /// What a replica of the result is told.
    pub fn shape(&self) -> &Shape {
        &self.shape
    }

    pub(super) fn view_mut(&mut self) -> &mut View {
        &mut self.view
    }

    /// Where every log is, by the name of its first source.
    pub(super) fn positions(&self) -> Value {
        let positions = self.logs.iter().filter_map(|log| {
            let position = log.position.clone()?;
            Some((log.name.clone(), position))
        });
        Value::Object(Arc::new(Object::from_pairs(positions)))
    }

    /// From now on a step takes at most one commit that has changes, so that
    /// every state of a source's commits is given.
    pub fn every_commit(&mut self) {
        self.each_commit = true;
    }

    /// The whole result now; None before the first step.
    pub fn value(&self) -> Option<Held> {
        self.started.then(|| self.view.value())
    }

    /// The last positions given are kept: the logs may forget up to them.
    pub fn stored(&self) {
        for log in &self.logs {
            if let Some(position) = &log.position {
                // A thread that is gone has nothing to forget.
                let _ = log.stored.send(position.clone());
            }
        }
    }

    /// Takes what the logs have, waiting up to `wait` for something, and makes
    /// one step of it. Until every log has given the rows there are, nothing is
    /// given but that it has not caught up. An error ends the following.
    pub fn next(&mut self, wait: Duration) -> Result<Moved, Error> {
        let until = Instant::now() + wait;
        let mut changes = Vec::new();
        let mut taken = 0;
        while taken < STEP {
            if self.run.is_cancelled() {
                return Err(Error::from(PackageError::cancelled()));
            }
            // Waits only while there is nothing to make a step of.
            let next = match taken {
                0 => {
                    let left = until.saturating_duration_since(Instant::now());
                    self.commits.recv_timeout(left.min(SLICE))
                }
                _ => self
                    .commits
                    .try_recv()
                    .map_err(|_| RecvTimeoutError::Timeout),
            };
            match next {
                Ok((log, commit)) => {
                    taken += 1;
                    let commit = commit?;
                    // The first rows are gathered whole: only what comes after
                    // them is taken a commit at a time.
                    let alone = self.each_commit
                        && !commit.changes.is_empty()
                        && (self.started || self.logs[log].resumed);
                    self.hear(log, commit, &mut changes)?;
                    if alone {
                        break;
                    }
                }
                Err(RecvTimeoutError::Timeout) => {
                    if taken > 0 || Instant::now() >= until {
                        break;
                    }
                }
                // Every thread is done, and all it sent is taken.
                Err(RecvTimeoutError::Disconnected) => {
                    if taken == 0 {
                        thread::sleep(until.saturating_duration_since(Instant::now()).min(SLICE));
                    }
                    break;
                }
            }
        }
        self.step(changes, taken > 0)
    }

    /// Takes one commit: into the first values, or into the step's changes.
    fn hear(
        &mut self,
        index: usize,
        commit: Commit,
        changes: &mut Vec<(SourceId, SourceChange)>,
    ) -> Result<(), Error> {
        let log = &mut self.logs[index];
        for (table, change) in commit.changes {
            let source = &mut self.sources[log.tables[table]];
            let Some(change) = source.table.change(change)? else {
                continue;
            };
            if self.started {
                changes.push((source.id, change));
                continue;
            }
            if log.resumed {
                self.early.push((source.id, change));
                continue;
            }
            source.first = match change {
                SourceChange::Value(value) => value,
                SourceChange::Change(change) => apply(&source.first, &change)
                    .map_err(|e| Error::new(ErrorKind::Execution, e.to_string()))?,
            };
        }
        log.caught_up = commit.caught_up;
        log.ended = commit.ended;
        log.started |= commit.ended || (commit.caught_up && commit.position.is_some());
        if commit.position.is_some() {
            log.position = commit.position;
        }
        Ok(())
    }

    fn step(
        &mut self,
        mut changes: Vec<(SourceId, SourceChange)>,
        heard: bool,
    ) -> Result<Moved, Error> {
        let ended = self.logs.iter().all(|log| log.ended);
        let caught_up = self.logs.iter().all(|log| log.caught_up || log.ended);
        // The first step waits for all the first rows.
        if !self.started {
            if !self.logs.iter().all(|log| log.started) {
                return Ok(Moved::default());
            }
            for log in self.logs.iter().filter(|log| !log.resumed) {
                let lacks = |&at: &usize| {
                    let source = &self.sources[at];
                    source.table.lacks(&source.first)
                };
                if log.tables.iter().any(lacks) {
                    let message = format!("{}: ended before it gave a value", log.name);
                    return Err(Error::new(ErrorKind::Package, message));
                }
            }
            changes = std::mem::take(&mut self.early);
            for log in self.logs.iter().filter(|log| !log.resumed) {
                for &at in &log.tables {
                    let source = &mut self.sources[at];
                    let first = std::mem::replace(&mut source.first, source.table.empty());
                    changes.push((source.id, SourceChange::Value(first)));
                }
            }
            for Reread(id) in std::mem::take(&mut self.reread) {
                changes.push((id, SourceChange::Value(self.view.read_source(id)?)));
            }
            self.started = true;
        } else if !heard {
            return Ok(Moved {
                caught_up,
                ended,
                ..Moved::default()
            });
        }
        let stepped = self.view.step(changes)?;
        Ok(Moved {
            change: stepped.change,
            positions: Some(self.positions()),
            caught_up,
            ended,
            error: stepped.error.map(Error::from),
        })
    }
}

impl Drop for Following {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}
