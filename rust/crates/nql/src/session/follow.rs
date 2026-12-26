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

use super::{session_error, Error, ErrorKind, Prepared};
use crate::change::Change;
use crate::error::{ErrorKind as QueryErrorKind, ExecutionError, NqlError};
use crate::maintain::{
    Closing, Finality, Never, Passed, SourceChange, SourceId, SourceInfo, View, ViewOptions,
};
use crate::package::{
    Commit, Commits, Feed, PackageError, Positions, Run, Shape, TableChange, Wanted,
};
use crate::plan::node::NodeKind;
use crate::plan::slots::post_order;
use crate::types::element::Kind;
use crate::types::time::Timestamp;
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
    /// The latest time a source gave the commits of this step.
    pub time: Option<Timestamp>,
    /// Every log had nothing more.
    pub caught_up: bool,
    /// Nothing will come any more.
    pub ended: bool,
    /// The result is an error: what was given before stands.
    pub error: Option<Error>,
    /// No row of a source with an event time comes before this any more: the
    /// least of the logs that say so, once all that say so have.
    pub watermark: Option<Timestamp>,
}

/// One open log, as far as its thread has been heard.
struct Heard {
    name: String,
    /// The sources of its tables, in the order it was opened for them.
    tables: Vec<usize>,
    position: Option<Value>,
    watermark: Option<Timestamp>,
    caught_up: bool,
    ended: bool,
    /// The first rows are all here.
    started: bool,
    stored: Sender<Value>,
}

struct Followed {
    id: SourceId,
    /// A list, or what may be null: it has a value from the start.
    may_be_empty: bool,
    /// The first rows, while they are gathered.
    first: Vec<SourceChange>,
}

/// What keeps a followed query's result.
enum Engine {
    /// The result as it is now.
    Current(View),
    /// Each row once, when it is final.
    Final(Closing),
}

impl Engine {
    fn step(
        &mut self,
        changes: Vec<(SourceId, SourceChange)>,
        passed: Passed,
    ) -> Result<(Option<Change>, Option<ExecutionError>), ExecutionError> {
        match self {
            Engine::Current(view) => {
                let stepped = view.step(changes)?;
                Ok((stepped.change, stepped.error))
            }
            Engine::Final(closing) => Ok((closing.step(changes, passed)?, None)),
        }
    }
}

/// A query followed: its view and the logs it is fed from.
pub struct Following {
    view: Engine,
    shape: Shape,
    sources: Vec<Followed>,
    logs: Vec<Heard>,
    commits: Receiver<(usize, Read)>,
    /// Told to the threads when this is dropped.
    stop: Arc<AtomicBool>,
    run: Run,
    started: bool,
    /// The latest of the commits heard since the last step.
    time: Option<Timestamp>,
}

/// A commit and the log's watermark after it.
type Read = crate::package::Result<(Commit, Option<Timestamp>)>;

/// Reads one log until it ends, fails or nobody listens.
fn read_log(
    index: usize,
    mut commits: Box<dyn Commits>,
    send: SyncSender<(usize, Read)>,
    stored: Receiver<Value>,
    stop: Arc<AtomicBool>,
) {
    let mut last: Option<(Option<Value>, bool, Option<Timestamp>)> = None;
    while !stop.load(Ordering::Relaxed) {
        if let Some(position) = stored.try_iter().last() {
            if let Err(error) = commits.stored(&position) {
                let _ = send.send((index, Err(error)));
                return;
            }
        }
        let commit = commits.next(SLICE);
        let commit = commit.map(|commit| (commit, commits.watermark()));
        let (news, over) = match &commit {
            Ok((commit, watermark)) => {
                let state = (commit.position.clone(), commit.caught_up, *watermark);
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

    /// The view that `follow` keeps current. Changes are all that is given,
    /// so the whole result is not kept.
    pub(super) fn view(&self) -> Result<View, Error> {
        let (plan, root) = &self.as_built;
        let options = ViewOptions {
            whole: false,
            moves: None,
            every_node: false,
        };
        Ok(View::new(plan, *root, &self.catalog, options)?)
    }

    /// Follows the query: opens the log of every source that has one. Sources
    /// without are read once, by the first step. Cancelling `run` ends it.
    pub fn follow(&self, run: Run) -> Result<Following, Error> {
        let view = Engine::Current(self.view()?);
        self.following(view, self.rows_only_come(), run)
    }

    /// `follow`, but each row of the result is given once, when nothing that
    /// can still come would change it, and nothing is then kept for it. The
    /// rows are in the order they became final. Refused, before anything is
    /// read, where no row ever would be.
    pub fn follow_final(&self, run: Run) -> Result<Following, Error> {
        let view = self.view()?;
        match view.finality() {
            Finality::Arrival => self.following(Engine::Current(view), true, run),
            Finality::Watermark(until) => {
                let (plan, root) = &self.as_built;
                let closing = View::closing(plan, *root, &self.catalog, until)?;
                self.following(Engine::Final(closing), true, run)
            }
            Finality::Never(never) => Err(self.never_final(never)),
        }
    }

    fn never_final(&self, never: Never) -> Error {
        let why = format!("no row of this result is ever final: {}", never.why);
        match self
            .as_built_spans
            .get(never.node.index())
            .copied()
            .flatten()
        {
            Some(span) => {
                let error = NqlError::new(QueryErrorKind::Annotation, why, span);
                Error::of_query(error, &self.query)
            }
            None => session_error(why),
        }
    }

    fn following(&self, view: Engine, grows: bool, run: Run) -> Result<Following, Error> {
        // The sources that change, by their log.
        let mut sources = Vec::new();
        let mut logs: Vec<(String, Feed, Vec<usize>, Vec<Wanted>)> = Vec::new();
        let found: Vec<SourceInfo> = match &view {
            Engine::Current(view) => view.sources().collect(),
            Engine::Final(closing) => closing.sources().collect(),
        };
        for source in found {
            let Some(feed) = source.feed.cloned() else {
                continue;
            };
            let at = sources.len();
            let wanted = Wanted {
                table: feed.table.clone(),
                fields: None,
            };
            let is_list = matches!(source.ty.kind, Kind::List(_));
            // No rows to begin with, so that the source is not read.
            let first = match is_list {
                true => vec![SourceChange::Table(TableChange::Rows(Vec::new()))],
                false => Vec::new(),
            };
            sources.push(Followed {
                id: source.id,
                may_be_empty: is_list || source.ty.optional,
                first,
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

        // Final rows are of what has come so far: no first rows are waited
        // for.
        let started = matches!(view, Engine::Final(_));

        // A thread for each log.
        let (send, commits) = sync_channel(WAITING);
        let stop = Arc::new(AtomicBool::new(false));
        let mut heard = Vec::new();
        for (index, (name, feed, tables, wanted)) in logs.into_iter().enumerate() {
            let opened = feed.log.open(&wanted, None, &run)?;
            let (stored, asked) = channel();
            let (send, stop) = (send.clone(), stop.clone());
            thread::Builder::new()
                .name(format!("log {name}"))
                .spawn(move || read_log(index, opened, send, asked, stop))
                .map_err(|e| session_error(format!("a thread: {e}")))?;
            heard.push(Heard {
                name,
                tables,
                position: None,
                watermark: None,
                caught_up: false,
                ended: false,
                started,
                stored,
            });
        }

        let shape = Shape {
            ty: self.ty().clone(),
            key: None,
            grows,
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
            time: None,
        })
    }
}

impl Following {
    /// What a replica of the result is told.
    pub fn shape(&self) -> &Shape {
        &self.shape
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
                    let (commit, watermark) = commit?;
                    self.logs[log].watermark = watermark.or(self.logs[log].watermark);
                    self.hear(log, commit, &mut changes)?;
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
            let change = SourceChange::Table(change);
            match self.started {
                true => changes.push((source.id, change)),
                false => source.first.push(change),
            }
        }
        self.time = self.time.max(commit.time);
        log.caught_up = commit.caught_up;
        log.ended = commit.ended;
        log.started |= commit.ended || (commit.caught_up && commit.position.is_some());
        if commit.position.is_some() {
            log.position = commit.position;
        }
        Ok(())
    }

    /// How far the watermarks of the logs have come together.
    fn passed(&self) -> Passed {
        let mut open = self.logs.iter().filter(|log| !log.ended).peekable();
        if open.peek().is_none() {
            return Passed::Everything;
        }
        let least = open.try_fold(None, |least: Option<Timestamp>, log| {
            let own = log.watermark?;
            Some(Some(least.map_or(own, |least| least.min(own))))
        });
        match least.flatten() {
            Some(time) => Passed::Time(time),
            None => Passed::Nothing,
        }
    }

    /// Rows that came after the final rows they belong to were given, and
    /// were left out of them.
    pub fn left_out(&self) -> u64 {
        match &self.view {
            Engine::Current(_) => 0,
            Engine::Final(closing) => closing.late(),
        }
    }

    /// What the view keeps, as entries.
    pub fn kept(&self) -> usize {
        match &self.view {
            Engine::Current(view) => view.kept().iter().map(|(_, n, _)| n).sum(),
            Engine::Final(closing) => closing.kept(),
        }
    }

    fn step(
        &mut self,
        mut changes: Vec<(SourceId, SourceChange)>,
        heard: bool,
    ) -> Result<Moved, Error> {
        let ended = self.logs.iter().all(|log| log.ended);
        let watermark = self.logs.iter().filter_map(|log| log.watermark).min();
        let caught_up = self.logs.iter().all(|log| log.caught_up || log.ended);
        // The first step waits for all the first rows.
        if !self.started {
            if !self.logs.iter().all(|log| log.started) {
                return Ok(Moved::default());
            }
            for log in &self.logs {
                let lacks = |&at: &usize| {
                    let source = &self.sources[at];
                    !source.may_be_empty && source.first.is_empty()
                };
                if log.tables.iter().any(lacks) {
                    let message = format!("{}: ended before it gave a value", log.name);
                    return Err(Error::new(ErrorKind::Package, message));
                }
            }
            for source in &mut self.sources {
                let first = std::mem::take(&mut source.first);
                changes.extend(first.into_iter().map(|change| (source.id, change)));
            }
            self.started = true;
        } else if !heard {
            return Ok(Moved {
                caught_up,
                ended,
                watermark,
                ..Moved::default()
            });
        }
        let (change, error) = self.view.step(changes, self.passed())?;
        let positions = self.logs.iter().filter_map(|log| {
            let position = log.position.clone()?;
            Some((log.name.clone(), position))
        });
        Ok(Moved {
            change,
            positions: Some(Value::Object(Arc::new(Object::from_pairs(positions)))),
            time: self.time.take(),
            caught_up,
            ended,
            error: error.map(Error::from),
            watermark,
        })
    }
}

impl Drop for Following {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}
