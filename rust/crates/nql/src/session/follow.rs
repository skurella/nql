//! Following: a prepared query's result kept current from the logs of its
//! sources.
//!
//! Each log is opened once, for all its tables, and read on a thread of its
//! own, so that none waits for another. [`Following::next`] takes what has
//! come as one step of the view; a commit is never split over two.

use std::collections::HashMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, sync_channel, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use super::{session_error, Error, ErrorKind, Prepared};
use crate::change::{Change, Entry, Held, ListChange, Rows};
use crate::error::ExecutionError;
use crate::exec::first_error;
use crate::maintain::{
    self, Closing, Finality, Passed, SourceChange, SourceId, StepResult, Stored, View, ViewOptions,
    Why,
};
use crate::package::{
    Cause, Commit, Commits, Feed, PackageError, Positions, Run, Shape, TableChange, Wanted,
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
    /// Final rows that held an error, and so were not given: what each said.
    pub left_out: Vec<String>,
    /// No row of a source with an event time comes before this any more: the
    /// least of the logs that say so, once all that say so have.
    pub watermark: Option<Timestamp>,
}

/// One open log, as far as its thread has been heard.
struct Heard {
    name: String,
    /// The sources of its tables, in the order it was opened for them.
    tables: Vec<usize>,
    /// Where the log is as far as the view has stepped.
    position: Option<Value>,
    /// Where it was heard to: the position once a step takes what came.
    heard: Option<Value>,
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

/// What keeps a followed query's result.
pub(super) enum Engine {
    /// The result as it is now. Where rows are asked for once, they are so as
    /// they come.
    Current(Box<View>, bool),
    /// Each row once, when it is final.
    Final(Box<Closing>),
}

impl Engine {
    pub fn view(&self) -> &View {
        match self {
            Engine::Current(view, _) => view,
            Engine::Final(closing) => closing.view(),
        }
    }

    fn step(
        &mut self,
        changes: Vec<(SourceId, SourceChange)>,
        passed: Passed,
    ) -> Result<StepResult, ExecutionError> {
        match self {
            Engine::Current(view, _) => view.step(changes),
            Engine::Final(closing) => Ok(StepResult {
                change: closing.step(changes, passed)?,
                error: None,
                rows: Vec::new(),
            }),
        }
    }

    pub fn give_rows(&mut self) {
        if let Engine::Current(view, _) = self {
            view.give_rows();
        }
    }

    pub fn load(&mut self, entries: Vec<Stored>) -> Result<(), ExecutionError> {
        match self {
            Engine::Current(view, _) => view.load(entries),
            Engine::Final(closing) => closing.load(entries),
        }
    }

    pub fn note_changes(&mut self) {
        match self {
            Engine::Current(view, _) => view.note_changes(),
            Engine::Final(closing) => closing.note_changes(),
        }
    }

    pub fn changes(&mut self) -> Vec<maintain::Entry> {
        match self {
            Engine::Current(view, _) => view.changes(),
            Engine::Final(closing) => closing.changes(),
        }
    }

    /// Whether the result holds an error.
    pub fn is_error(&self) -> bool {
        self.view().is_error() && matches!(self, Engine::Current(..))
    }

    /// The whole value of a view that keeps it.
    pub fn value(&self) -> Held {
        self.view().value()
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
    /// The view takes rows as they come, so the first ones are not gathered:
    /// each batch is a step, and the whole value is given once all are in.
    eager: bool,
    /// One step for each commit that has changes.
    each_commit: bool,
    /// Gone on from a saved state: the view was loaded.
    resumed: bool,
    /// Whether rows that are final as they come have been given.
    final_begun: bool,
    /// The latest of the commits heard since the last step.
    time: Option<Timestamp>,
    /// What the logs gave to be kept, by their names, not yet taken: of the
    /// steps made, and of what has been heard since.
    remembered: Vec<(String, Value, Option<Value>)>,
    unstepped: Vec<(String, Value, Option<Value>)>,
    /// A log's error, given once the step of what came before it is made.
    failed: Option<Error>,
    /// A step of the view failed part way: nothing of the view is to be saved.
    broken: bool,
    /// Whether what the logs give to be kept is kept.
    keeps: bool,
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

/// Why a query over inputs that stay as they are is not followed.
pub const NOTHING_TO_FOLLOW: &str = "nothing this query reads can change: there is nothing to follow (files of JSON lines or CSV, pipes, change logs, Kafka topics, Postgres and the clock can be followed)";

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

    /// `follow`, but each row of the result is given once, when nothing that
    /// can still come would change it, and nothing is then kept for it. The
    /// rows are in the order they became final. Refused, before anything is
    /// read, where no row ever would be.
    pub fn follow_final(&self, run: Run) -> Result<Following, Error> {
        let engine = self.engine(true)?;
        self.follow_view(engine, run, None, true, None, false)
    }

    fn following(&self, run: Run, whole: bool, at_once: bool) -> Result<Following, Error> {
        // Where rows are taken as columns and do not add up in the view, the
        // whole value can be asked for at the end of the first rows.
        let mut view = self.view(true)?;
        let eager = view.takes_columns() && !view.rows_only_come();
        if !whole && !eager {
            view = self.view(false)?;
        }
        let engine = Engine::Current(Box::new(view), false);
        let mut following = self.follow_view(engine, run, None, at_once, None, false)?;
        following.eager = eager && !whole && following.logs.iter().all(|log| log.grows);
        Ok(following)
    }

    /// What keeps the result current: with `final_rows`, what gives each row
    /// once, and otherwise the view.
    pub(super) fn engine(&self, final_rows: bool) -> Result<Engine, Error> {
        let view = self.view(false)?;
        if !final_rows {
            return Ok(Engine::Current(Box::new(view), false));
        }
        match view.finality() {
            Finality::Arrival => {
                let mut view = view;
                view.errors_by_row();
                Ok(Engine::Current(Box::new(view), true))
            }
            Finality::Watermark(until) => {
                let (plan, root) = &self.as_built;
                let closing = View::closing(plan, *root, &self.catalog, until)?;
                Ok(Engine::Final(Box::new(closing)))
            }
            Finality::Never(never) => {
                let span = self.as_built_spans.get(never.node.index());
                Err(self.never_final(never.why, span.copied().flatten()))
            }
        }
    }

    /// Follows `engine`, which is of this query and, with `resume`, loaded.
    pub(super) fn follow_view(
        &self,
        view: Engine,
        run: Run,
        mut resume: Option<Resume>,
        at_once: bool,
        reader: Option<(&str, bool)>,
        reader_keeps: bool,
    ) -> Result<Following, Error> {
        // The sources that change, by their log.
        let mut sources = Vec::new();
        let mut logs: Vec<(String, Feed, Vec<usize>, Vec<Wanted>)> = Vec::new();
        for source in view.view().sources() {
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
                // Positions are kept by the log's name, so each has its own.
                None => {
                    let mut name = source.name.to_string();
                    let mut number = 1;
                    while logs.iter().any(|log| log.0 == name) {
                        number += 1;
                        name = format!("{}#{number}", source.name);
                    }
                    logs.push((name, feed, vec![at], vec![wanted]));
                }
            }
        }
        if logs.is_empty() {
            return Err(session_error(NOTHING_TO_FOLLOW));
        }

        // Where every log only grows and so does the result, no log's first
        // rows need be waited for; final rows are of what has come so far.
        let grows = logs.iter().all(|(_, feed, ..)| feed.grows || feed.appends);
        let streams = match &view {
            Engine::Current(view, always) => *always || at_once && grows && view.rows_only_come(),
            Engine::Final(_) => true,
        };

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
                    // Final rows are saved before every log has been heard:
                    // nothing was taken from one without a position.
                    let unread = matches!(view, Engine::Final(_) | Engine::Current(_, true));
                    match found {
                        None if unread => None,
                        _ => Some(found.ok_or_else(|| session_error(missing()))?.clone()),
                    }
                }
                None => None,
            };
            let (resumed, position) = (from.is_some(), from);
            let grows = feed.grows || feed.appends;
            let own = reader.and_then(|(reader, keeps)| feed.log.for_reader(reader, keeps));
            let log = own.unwrap_or(feed.log);
            // What a restart needs beside the position is given entry by entry,
            // and kept by a reader with a state. Without one nothing goes on
            // from a position, which so need not hold it.
            let kept = resume.as_mut().and_then(|r| r.remembered.remove(&name));
            let kept = kept.unwrap_or_default();
            let opened = log.open_keeping(&wanted, position.as_ref(), kept, &run)?;
            let (stored, asked) = channel();
            let (send, stop) = (send.clone(), stop.clone());
            let reading = name.clone();
            thread::Builder::new()
                .name(format!("log {name}"))
                .spawn(move || {
                    // A panic is the log's error, else it would only go quiet
                    // while the others go on.
                    let told = send.clone();
                    let read = || read_log(index, opened, send, asked, stop);
                    if catch_unwind(AssertUnwindSafe(read)).is_err() {
                        let broke = format!("a bug in nq stopped reading {reading}");
                        let broke = PackageError::new(broke).because(Cause::Refused);
                        let _ = told.send((index, Err(broke)));
                    }
                })
                .map_err(|e| session_error(format!("a thread: {e}")))?;
            heard.push(Heard {
                name,
                tables,
                heard: position.clone(),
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
            key: self.row_key(),
            grows: match &view {
                Engine::Current(view, always) => {
                    *always || matches!(self.ty().kind, Kind::List(_)) && view.rows_only_come()
                }
                Engine::Final(_) => true,
            },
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
            final_begun: resume.is_some(),
            time: None,
            remembered: Vec::new(),
            unstepped: Vec::new(),
            failed: None,
            broken: false,
            keeps: reader_keeps,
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

    pub(super) fn view_mut(&mut self) -> &mut Engine {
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
        match &self.view {
            Engine::Current(view, _) => view.errors_stay(),
            Engine::Final(_) => true,
        }
    }

    /// Asks for the rows that come, where the result's rows only come: they
    /// are then given as `rows` and in no change, where that costs less.
    pub fn give_rows(&mut self) {
        self.view.give_rows();
    }

    /// Whether a step failed part way, so that what the view holds is of no
    /// position.
    pub(super) fn is_broken(&self) -> bool {
        self.broken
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
    /// given but that it has not caught up. An error ends the following; what
    /// was taken before a log's error is made a step first.
    pub fn next(&mut self, wait: Duration) -> Result<Moved, Error> {
        if let Some(error) = &self.failed {
            return Err(error.clone());
        }
        let until = Instant::now() + wait;
        let mut changes = Vec::new();
        let (mut taken, mut rows) = (0, 0);
        while taken < STEP && rows < ROWS {
            if self.run.is_cancelled() {
                // What was taken is a step, and the next call says so.
                if taken > 0 {
                    break;
                }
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
                    let (commit, watermark, remembered) = match commit {
                        Ok(read) => read,
                        Err(error) => {
                            let error = Error::from(error);
                            self.failed = Some(error.clone());
                            match taken {
                                0 => return Err(error),
                                _ => break,
                            }
                        }
                    };
                    taken += 1;
                    let name = &self.logs[log].name;
                    let remembered = remembered.into_iter().filter(|_| self.keeps);
                    self.unstepped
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
        let mut moved = self.step(changes, taken > 0)?;
        // Not all there was: the error is still to be given.
        moved.caught_up &= self.failed.is_none();
        Ok(moved)
    }

    /// One step of the view; with it the logs are as far as they were heard.
    fn step_view(&mut self, changes: Vec<(SourceId, SourceChange)>) -> Result<StepResult, Error> {
        let passed = self.passed();
        let stepped = self.view.step(changes, passed);
        self.broken |= stepped.is_err();
        let stepped = stepped?;
        for log in &mut self.logs {
            log.position.clone_from(&log.heard);
        }
        self.remembered.append(&mut self.unstepped);
        Ok(stepped)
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
            log.heard = commit.position;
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
            Engine::Current(..) => 0,
            Engine::Final(closing) => closing.late(),
        }
    }

    /// What the view keeps, as entries.
    pub fn kept(&self) -> usize {
        match &self.view {
            Engine::Current(view, _) => view.kept().iter().map(|(_, n, _)| n).sum(),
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
                false => Some(self.step_view(all)?),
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
        let stepped = self.step_view(changes)?;
        let (change, left_out) = match &mut self.view {
            Engine::Current(_, false) => (stepped.change, Vec::new()),
            Engine::Current(_, true) => self.as_final(stepped.change)?,
            Engine::Final(closing) => (stepped.change, closing.take_errors()),
        };
        let error = stepped.error.map(Error::from);
        let mut moved = self.moved(change, ended, caught_up, watermark, error);
        (moved.rows, moved.left_out) = (stepped.rows, left_out);
        Ok(moved)
    }

    /// The change of rows that are final as they come, without those that are
    /// an error, and what those say. A row given never changes: where one
    /// does, that is a bug, which ends the following.
    fn as_final(&mut self, change: Option<Change>) -> Result<(Option<Change>, Vec<String>), Error> {
        let changed = || {
            let message = "final rows: a row given already changed (a bug in nq)";
            Error::from(ExecutionError(message.to_string()))
        };
        let mut left_out = Vec::new();
        let mut kept = |value: &Held| match first_error(&value.to_value()) {
            Some(message) => {
                left_out.push(message.to_string());
                false
            }
            None => true,
        };
        let change = match change {
            None => None,
            Some(Change::Set(Held::List(rows))) if !self.final_begun => {
                let rows = rows.iter().filter(|(_, _, value)| kept(value));
                let rows = rows.map(|(id, place, value)| (id, place, value.clone()));
                Some(Change::Set(Held::List(Rows::from_keyed(rows))))
            }
            Some(Change::Set(Held::Value(Value::Error(message)))) => {
                return Err(Error::from(ExecutionError(message.to_string())));
            }
            Some(Change::List(list)) => {
                let mut entries = Vec::new();
                for (id, entry) in list.entries() {
                    let Entry::Insert { value, .. } = entry else {
                        return Err(changed());
                    };
                    if kept(value) {
                        entries.push((id.clone(), entry.clone()));
                    }
                }
                ListChange::build(entries)
            }
            Some(_) => return Err(changed()),
        };
        self.final_begun = true;
        Ok((change, left_out))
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
            left_out: Vec::new(),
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
