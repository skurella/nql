//! Following: a prepared query's result kept current from the logs of its
//! sources.
//!
//! Each log is opened once, for all its tables, and read on a thread of its
//! own, so that none waits for another. [`Following::next`] takes what has
//! come as one step of the view; a commit is never split over two.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, sync_channel, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use super::{session_error, Error, ErrorKind, Prepared};
use crate::change::{Change, Held};
use crate::maintain::{SourceChange, SourceId, View, ViewOptions, Why};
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
/// A step takes no more commits once it has this many rows: larger ones cost
/// more per row, as they no longer fit the processor's caches.
const ROWS: usize = 1000;

/// What a step of a followed query gave.
#[derive(Debug, Default)]
pub struct Moved {
    /// The change of the result since the last one given. The first one sets
    /// the whole value.
    pub change: Option<Change>,
    /// Rows that came to the result, in place of a change, after
    /// [`Following::give_rows`].
    pub rows: Vec<Value>,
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
    /// Whether its log only adds rows.
    grows: bool,
}

struct Followed {
    id: SourceId,
    /// A list, or what may be null: it has a value from the start.
    may_be_empty: bool,
    /// The first rows, while they are gathered.
    first: Vec<SourceChange>,
}

/// A query followed: its view and the logs it is fed from.
pub struct Following {
    view: View,
    shape: Shape,
    sources: Vec<Followed>,
    logs: Vec<Heard>,
    commits: Receiver<(usize, Read)>,
    /// Told to the threads when this is dropped.
    stop: Arc<AtomicBool>,
    run: Run,
    started: bool,
    /// The view takes rows as they come, so the first ones are not gathered:
    /// each batch is a step, and the whole value is given once all are in.
    eager: bool,
    /// One step for each commit that has changes.
    each_commit: bool,
    /// Gone on from a saved state: the view was loaded.
    resumed: bool,
    /// The latest of the commits heard since the last step.
    time: Option<Timestamp>,
    /// What the logs gave to be kept, by their names, not yet taken.
    remembered: Vec<(String, Value, Option<Value>)>,
}

/// What a view that was loaded goes on from.
pub(super) struct Resume {
    /// Each log's saved position, by its name.
    pub positions: Value,
    /// What each log gave to be kept.
    pub remembered: HashMap<String, Vec<(Value, Value)>>,
}

/// A commit and the log's watermark after it.
type Read = crate::package::Result<(Commit, Option<Timestamp>, Remembered)>;

/// What a log gives to be kept beside its position: entries that differ.
pub(super) type Remembered = Vec<(Value, Option<Value>)>;

/// About how many rows a change brings.
fn count(change: &TableChange) -> usize {
    match change {
        TableChange::Append { rows, .. } => rows.len(),
        TableChange::Rows(changes) => changes.len(),
        TableChange::Clear | TableChange::Change(_) => 1,
    }
}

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
        let commit = commit.map(|commit| {
            let watermark = commits.watermark();
            (commit, watermark, commits.remembered())
        });
        let (news, over) = match &commit {
            Ok((commit, watermark, remembered)) => {
                let state = (commit.position.clone(), commit.caught_up, *watermark);
                let news = !commit.changes.is_empty() || !remembered.is_empty();
                let news = news || last.as_ref() != Some(&state);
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
    /// that they can be passed on holding nothing.
    pub fn rows_only_come(&self) -> bool {
        let list = matches!(self.ty().kind, Kind::List(_)) && !self.ty().optional;
        list && self.view(false).is_ok_and(|view| view.rows_only_come())
    }

    /// The view of the query as its sources' readers say they change.
    pub(super) fn view(&self, whole: bool) -> Result<View, Error> {
        self.view_with(ViewOptions {
            whole,
            moves: None,
            every_node: false,
        })
    }

    fn view_with(&self, options: ViewOptions) -> Result<View, Error> {
        let (plan, root) = &self.as_built;
        Ok(View::new(plan, *root, &self.catalog, options)?)
    }

    /// Why the value at `path` of the result is what it is: see
    /// [`View::path`] for what a path is. The sources are read whole.
    pub fn why(&self, path: &str) -> Result<Why, Error> {
        // A view that keeps every source's rows, to read them again.
        let mut view = self.view_with(ViewOptions {
            whole: true,
            moves: None,
            every_node: true,
        })?;
        view.step(Vec::new())?;
        let path = view.path(path)?;
        Ok(view.why(&path))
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
        self.following(run, true, false)
    }

    /// `follow` for a caller that keeps the value itself, from the changes:
    /// the whole value is not kept here. Where the result's rows only come,
    /// they are given as soon as they are read, not once all there are have
    /// been.
    pub fn follow_replica(&self, run: Run) -> Result<Following, Error> {
        self.following(run, false, true)
    }

    fn following(&self, run: Run, whole: bool, at_once: bool) -> Result<Following, Error> {
        // Where rows are taken as columns and do not add up in the view, the
        // whole value can be asked for at the end of the first rows.
        let mut view = self.view(true)?;
        let eager = view.takes_columns() && !view.rows_only_come();
        if !whole && !eager {
            view = self.view(false)?;
        }
        let mut following = self.follow_view(view, run, None, at_once, None, false)?;
        following.eager = eager && !whole && following.logs.iter().all(|log| log.grows);
        Ok(following)
    }

    /// Follows `view`, which is of this query and, with `resume`, loaded.
    pub(super) fn follow_view(
        &self,
        view: View,
        run: Run,
        mut resume: Option<Resume>,
        at_once: bool,
        reader: Option<(&str, bool)>,
        reader_keeps: bool,
    ) -> Result<Following, Error> {
        // The sources that change, by their log.
        let mut sources = Vec::new();
        let mut logs: Vec<(String, Feed, Vec<usize>, Vec<Wanted>)> = Vec::new();
        for source in view.sources() {
            let Some(feed) = source.feed.cloned() else {
                continue;
            };
            let at = sources.len();
            let wanted = Wanted {
                table: feed.table.clone(),
                fields: None,
            };
            let is_list = matches!(source.ty.kind, Kind::List(_));
            // No rows to begin with, so that the source is not read; a view
            // that was loaded holds its rows already.
            let first = match is_list && resume.is_none() {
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

        // Where every log only grows and so does the result, no log's first
        // rows need be waited for.
        let grows = logs.iter().all(|(_, feed, ..)| feed.grows || feed.appends);
        let streams = at_once && grows && view.rows_only_come();

        // A thread for each log.
        let (send, commits) = sync_channel(WAITING);
        let stop = Arc::new(AtomicBool::new(false));
        let mut heard = Vec::new();
        for (index, (name, feed, tables, wanted)) in logs.into_iter().enumerate() {
            let from = match &resume {
                Some(Resume { positions, .. }) => {
                    let found = match positions {
                        Value::Object(positions) => positions.get(&name),
                        _ => None,
                    };
                    let missing = || format!("the state has no position of {name} to go on from");
                    Some(found.ok_or_else(|| session_error(missing()))?.clone())
                }
                None => None,
            };
            let (resumed, position) = (from.is_some(), from);
            let grows = feed.grows || feed.appends;
            let own = reader.and_then(|(reader, keeps)| feed.log.for_reader(reader, keeps));
            let log = own.unwrap_or(feed.log);
            // Only a reader that keeps a state can be given entries to keep.
            let opened = match reader_keeps {
                true => {
                    let kept = resume.as_mut().and_then(|r| r.remembered.remove(&name));
                    log.open_keeping(&wanted, position.as_ref(), kept.unwrap_or_default(), &run)?
                }
                false => log.open(&wanted, position.as_ref(), &run)?,
            };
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
                watermark: None,
                caught_up: false,
                ended: false,
                started: streams || resumed,
                grows,
                stored,
            });
        }

        let shape = Shape {
            ty: self.ty().clone(),
            key: None,
            grows: matches!(self.ty().kind, Kind::List(_)) && view.rows_only_come(),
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
            eager: false,
            each_commit: false,
            resumed: resume.is_some(),
            time: None,
            remembered: Vec::new(),
        })
    }
}

impl Following {
    /// What a replica of the result is told.
    pub fn shape(&self) -> &Shape {
        &self.shape
    }

    pub(super) fn take_remembered(&mut self) -> Vec<(String, Value, Option<Value>)> {
        std::mem::take(&mut self.remembered)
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

    /// The whole result now; None before the first step. Only of `follow`.
    pub fn value(&self) -> Option<Held> {
        self.started.then(|| self.view.value())
    }

    /// Whether an error in the result would never go again.
    pub fn errors_stay(&self) -> bool {
        self.view.errors_stay()
    }

    /// Asks for the rows that come, where the result's rows only come: they
    /// are then given as `rows` and in no change, where that costs less.
    pub fn give_rows(&mut self) {
        self.view.give_rows();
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
        let (mut taken, mut rows) = (0, 0);
        while taken < STEP && rows < ROWS {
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
                    let (commit, watermark, remembered) = commit?;
                    let name = &self.logs[log].name;
                    let remembered = remembered.into_iter();
                    self.remembered
                        .extend(remembered.map(|(key, value)| (name.clone(), key, value)));
                    rows += commit.changes.iter().map(|(_, c)| count(c)).sum::<usize>();
                    self.logs[log].watermark = watermark.or(self.logs[log].watermark);
                    // The first rows are gathered whole: only what comes after
                    // them is taken a commit at a time.
                    let alone = self.each_commit
                        && !commit.changes.is_empty()
                        && (self.started || self.resumed);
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
            let change = SourceChange::Table(change);
            match self.started || self.eager {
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

    fn step(
        &mut self,
        mut changes: Vec<(SourceId, SourceChange)>,
        heard: bool,
    ) -> Result<Moved, Error> {
        let ended = self.logs.iter().all(|log| log.ended);
        let watermark = self.logs.iter().filter_map(|log| log.watermark).min();
        let caught_up = self.logs.iter().all(|log| log.caught_up || log.ended);
        // Rows taken as they come make a step each time, and the value is
        // given once all first rows are in.
        if !self.started && self.eager {
            let mut all = Vec::new();
            for source in &mut self.sources {
                let first = std::mem::take(&mut source.first);
                all.extend(first.into_iter().map(|change| (source.id, change)));
            }
            all.append(&mut changes);
            let stepped = match all.is_empty() {
                true => None,
                false => Some(self.view.step(all)?),
            };
            let error = stepped.and_then(|stepped| stepped.error);
            if !self.logs.iter().all(|log| log.started) || error.is_some() {
                return Ok(Moved {
                    ended: ended && error.is_some(),
                    error: error.map(Error::from),
                    ..Moved::default()
                });
            }
            self.started = true;
            let change = Some(Change::Set(self.view.value()));
            return Ok(self.moved(change, ended, caught_up, watermark, None));
        }

        // The first step waits for all the first rows.
        if !self.started {
            if !self.logs.iter().all(|log| log.started) {
                return Ok(Moved::default());
            }
            for log in self.logs.iter().filter(|_| !self.resumed) {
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
        let stepped = self.view.step(changes)?;
        let error = stepped.error.map(Error::from);
        let mut moved = self.moved(stepped.change, ended, caught_up, watermark, error);
        moved.rows = stepped.rows;
        Ok(moved)
    }

    /// What a step that was made gave.
    fn moved(
        &mut self,
        change: Option<Change>,
        ended: bool,
        caught_up: bool,
        watermark: Option<Timestamp>,
        error: Option<Error>,
    ) -> Moved {
        Moved {
            change,
            rows: Vec::new(),
            positions: Some(self.positions()),
            time: self.time.take(),
            caught_up,
            ended,
            error,
            watermark,
        }
    }
}

impl Drop for Following {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}
