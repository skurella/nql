//! A view that gives each row of its result once, when it is final, and then
//! keeps nothing for it.
//!
//! The view is kept current as any other. When a watermark passes what a row
//! waits for, the row is given. Then the source rows that no row still open
//! can read are taken from the view, which drops what it kept for them.
//!
//! What waits is saved with the view, so that a view made from a save gives no
//! row twice and loses none: the entries of the nodes `final.…`.

use std::collections::{BTreeMap, BTreeSet};

use super::finality::{Span, Until};
use super::save::{Entry as Differs, Stored};
use super::sources::{SourceChange, SourceId, SourceInfo};
use super::tables::{Saved, Table, When};
use super::view::View;
use crate::change::bytes::{self, decode, encode};
use crate::change::{apply, Change, Entry, Held, Key, ListChange, Rows};
use crate::error::ExecutionError;
use crate::exec::first_error;
use crate::package::TableChange;
use crate::plan::node::NodeId;
use crate::types::time::{Length, Timestamp};
use crate::types::ty::struct_element;
use crate::types::value::Value;

const SECOND: i128 = 1_000_000_000;
/// Before every time: what waits for nothing.
const ALWAYS: i128 = i128::MIN;

/// How far the watermarks have come.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Passed {
    /// Some source has said nothing yet.
    Nothing,
    /// No row before this comes any more.
    Time(Timestamp),
    /// Every log has ended.
    Everything,
}

fn nanos(time: Timestamp) -> i128 {
    i128::from(time.secs) * SECOND + i128::from(time.nanos)
}

fn timestamp(nanos: i128) -> Timestamp {
    let secs = nanos.div_euclid(SECOND);
    Timestamp {
        secs: secs.clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64,
        nanos: nanos.rem_euclid(SECOND) as u32,
    }
}

fn time_of(value: &Value) -> Option<i128> {
    match value {
        Value::Timestamp(time) => Some(nanos(*time)),
        Value::Date(days) => Some(nanos(Timestamp::from_date(*days))),
        _ => None,
    }
}

/// Where the window of `length` that starts at `start` ends.
fn end(start: i128, length: Length) -> i128 {
    match timestamp(start).checked_add(length) {
        Some(end) => nanos(end),
        None => i128::MAX,
    }
}

/// Whether two values are written the same, as a value with a NaN is itself.
fn same(a: &Held, b: &Held) -> bool {
    encode(|w| w.held(a)) == encode(|w| w.held(b))
}

/// A bug of nq's: what was given as final was not.
fn changed_given() -> ExecutionError {
    ExecutionError("final rows: a row given already changed (a bug in nq)".to_string())
}

/// What a change of lists, one per group, says of their elements: each by
/// its group and id, with what it now is, or None where it went.
fn changed(change: Option<&Change>) -> Vec<(Key, Key, Option<Held>)> {
    fn elements(group: &Key, change: &Change, out: &mut Vec<(Key, Key, Option<Held>)>) {
        match change {
            Change::Set(Held::List(all)) => {
                let found = all.iter();
                out.extend(found.map(|(id, _, value)| (group.clone(), id, Some(value.clone()))));
            }
            Change::List(list) => {
                for (id, entry) in list.entries() {
                    let found = match entry {
                        Entry::Insert { value, .. } => Some(value.clone()),
                        Entry::Remove => None,
                        // A session that stays: what of it changed.
                        Entry::Update {
                            change: Some(Change::Struct(fields)),
                            ..
                        } => {
                            let end = fields.iter().find_map(|(at, change)| match change {
                                Change::Set(value) if *at == 1 => Some(value.clone()),
                                _ => None,
                            });
                            let Some(end) = end else { continue };
                            Some(Held::Struct(vec![end.clone(), end].into()))
                        }
                        Entry::Update {
                            change: Some(Change::Set(value)),
                            ..
                        } => Some(value.clone()),
                        Entry::Update { .. } => continue,
                    };
                    out.push((group.clone(), id.clone(), found));
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    match change {
        Some(Change::Set(Held::List(groups))) => {
            for (group, _, value) in groups.iter() {
                elements(&group, &Change::Set(value.clone()), &mut out);
            }
        }
        Some(Change::List(list)) => {
            for (group, entry) in list.entries() {
                match entry {
                    Entry::Insert { value, .. } => {
                        elements(group, &Change::Set(value.clone()), &mut out);
                    }
                    Entry::Update {
                        change: Some(change),
                        ..
                    } => elements(group, change, &mut out),
                    // A group that goes took its rows and sessions with it.
                    _ => {}
                }
            }
        }
        _ => {}
    }
    out
}

/// How the rows of one source are timed.
struct Timed {
    /// Which field of a row is its event time.
    field: usize,
    anchor: bool,
    /// Where the anchor's rows look at this source: how far behind their own
    /// time, where that is bounded.
    matched: Vec<Option<i128>>,
    /// The ids of the rows the view has, by when they can go.
    going: BTreeSet<(i128, Key)>,
}

/// A time that waits, as it is saved.
fn instant(wait: i128) -> Value {
    Value::Bytes(wait.to_be_bytes().as_slice().into())
}

fn waiting(value: &Value) -> Option<i128> {
    let Value::Bytes(bytes) = value else {
        return None;
    };
    let bytes: &[u8] = bytes;
    Some(i128::from_be_bytes(bytes.try_into().ok()?))
}

/// Every entry of a table.
fn all<T: Clone>(table: &Table<T>) -> Vec<(Key, T)> {
    table.under(When::After, &Key::empty())
}

/// What a closing view keeps beside its view, each entry saved as it changes.
#[derive(Default)]
struct Waiting {
    /// The whole result of the view, by id its place and value: the rows open,
    /// and those given whose source rows are not gone.
    rows: Table<(Key, Held)>,
    given: Table<()>,
    /// What each open row waits for: a group by its id, or a row by its own.
    waits: Table<Value>,
    /// By source and row: when the source row can go.
    going: Table<Value>,
    /// By group and row, of sessions: the row's time.
    members: Table<Value>,
    /// Under the empty key: how far the watermarks came, how many rows were
    /// given, whether any step was, and how many came late.
    meta: Table<Value>,
}

impl Waiting {
    fn tables(&self) -> [(&'static str, Saved<'_>); 6] {
        [
            ("final.rows", Saved::Helds(&self.rows)),
            ("final.given", Saved::Marks(&self.given)),
            ("final.waits", Saved::Values(&self.waits)),
            ("final.going", Saved::Values(&self.going)),
            ("final.members", Saved::Values(&self.members)),
            ("final.meta", Saved::Values(&self.meta)),
        ]
    }
}

/// The key in `going` of the row `id` of a source.
fn leaving(source: SourceId, id: &Key) -> Key {
    Key::index(source.0).join(id)
}

/// A view that gives final rows.
pub struct Closing {
    view: View,
    until: Until,
    /// How long after its time a row of the anchor can still be changed by
    /// another source's rows.
    ahead: i128,
    timed: BTreeMap<SourceId, Timed>,
    waiting: Waiting,
    /// The open rows, by what they wait for and then their places.
    queue: BTreeSet<(i128, Key, Key)>,
    passed: i128,
    count: usize,
    started: bool,
    /// Rows that came after what they belong to was given.
    late: u64,
    /// The errors of the rows left out since they were last asked for.
    errors: Vec<String>,
    /// The latest time of a row of the anchor.
    latest: i128,
    /// While the whole result is an error: what it says, and the latest time
    /// of a row when it came to be one.
    error: Option<(i128, String)>,
}

impl Closing {
    /// `view`, made to close by `until`, of its own plan.
    pub(super) fn new(view: View, until: Until) -> Closing {
        let ahead = until.matched.iter().map(|m| m.ahead).max();
        let mut timed: BTreeMap<SourceId, Timed> = BTreeMap::new();
        for source in view.sources() {
            let anchor = source.id == until.anchor;
            let matched: Vec<Option<i128>> = until
                .matched
                .iter()
                .filter(|m| m.source == source.id)
                .map(|m| m.behind)
                .collect();
            if !anchor && matched.is_empty() {
                continue;
            }
            let field = match anchor {
                true => &until.field,
                false => {
                    let found = until.matched.iter().find(|m| m.source == source.id);
                    &found.expect("a match of the source").field
                }
            };
            let row = struct_element(source.ty);
            let field = row.field_index(field).expect("the event time's field");
            let going = BTreeSet::new();
            timed.insert(
                source.id,
                Timed {
                    field,
                    anchor,
                    matched,
                    going,
                },
            );
        }
        Closing {
            view,
            // Nothing is given before its own time, however early what it
            // looks at ends.
            ahead: ahead.unwrap_or(0).max(0),
            until,
            timed,
            waiting: Waiting::default(),
            queue: BTreeSet::new(),
            passed: ALWAYS,
            count: 0,
            started: false,
            late: 0,
            errors: Vec::new(),
            latest: ALWAYS,
            error: None,
        }
    }

    pub fn sources(&self) -> impl Iterator<Item = SourceInfo<'_>> {
        self.view.sources()
    }

    /// For each final row that held an error, and so was not given, what it
    /// said; each once.
    pub fn take_errors(&mut self) -> Vec<String> {
        std::mem::take(&mut self.errors)
    }

    /// Rows that came after the rows they belong to were given, and were left
    /// out.
    pub fn late(&self) -> u64 {
        self.late
    }

    /// What is kept, as entries: the view's, and the rows that wait.
    pub fn kept(&self) -> usize {
        let view: usize = self.view.kept().iter().map(|(_, n, _)| n).sum();
        let waiting = &self.waiting;
        let held = waiting.rows.kept().entries + waiting.given.kept().entries;
        let waits = waiting.waits.kept().entries + waiting.going.kept().entries;
        view + held + waits + waiting.members.kept().entries + self.queue.len()
    }

    /// When the anchor's row of the time `at` can go: when the last row or
    /// group it is in is final.
    fn anchor_goes(&self, at: i128) -> i128 {
        let after = |end: i128| end.saturating_add(self.ahead);
        match self.until.groups {
            None if self.until.matched.is_empty() => ALWAYS,
            // A row at the watermark is not late: it stays open past its
            // time.
            None => after(at).max(at.saturating_add(1)),
            // Nor is a row that is in no window late.
            Some((_, _, span, _)) => after(match span {
                Span::Instant => at.saturating_add(1),
                Span::Truncated(length) => end(nanos(timestamp(at).floor(length)), length),
                // Not before its own time: windows further apart than they
                // are long leave times in none.
                Span::Sliding { size, every } => {
                    end(nanos(timestamp(at).floor(every)), size).max(at.saturating_add(1))
                }
            }),
        }
    }

    /// When the row of `source` at `at` can go; None: never.
    fn goes(&self, source: &Timed, at: i128) -> Option<i128> {
        // A row of sessions goes when its session does.
        if self.until.sessions.is_some() {
            return None;
        }
        let mut goes = source.anchor.then(|| self.anchor_goes(at));
        for behind in &source.matched {
            // The last anchor row that looks at it.
            let last = at.saturating_add((*behind)?);
            let other = self.anchor_goes(last).max(last.saturating_add(1));
            goes = goes.max(Some(other));
        }
        goes
    }

    /// Notes the rows that come, leaving out those that nothing open can
    /// read.
    /// Gives the ids of the rows taken in of a result of sessions, which may
    /// not all be in one.
    fn take_in(&mut self, id: SourceId, rows: &mut Vec<(Key, Value)>) -> Vec<Key> {
        let Some(source) = self.timed.get(&id) else {
            return Vec::new();
        };
        let dropped = self.view.drops(id);
        let mut going = Vec::new();
        let mut waits = Vec::new();
        let mut late = 0;
        let mut latest = self.latest;
        let mut taken = Vec::new();
        let sessions = self.until.sessions.is_some() && source.anchor;
        rows.retain(|(key, row)| {
            let Value::Struct(fields) = row else {
                return true;
            };
            let Some(at) = time_of(&fields[source.field]) else {
                return true;
            };
            let goes = self.goes(source, at);
            if goes.is_some_and(|goes| goes != ALWAYS && goes <= self.passed) {
                late += u64::from(source.anchor);
                return false;
            }
            if source.anchor {
                latest = latest.max(at);
            }
            if sessions {
                taken.push(key.clone());
            }
            // Rows that are dropped after the step need not be kept track of.
            if let Some(goes) = goes.filter(|_| !dropped) {
                going.push((goes, key.clone()));
            }
            if source.anchor && self.until.groups.is_none() && self.until.sessions.is_none() {
                let wait = match self.until.matched.is_empty() {
                    true => ALWAYS,
                    false => at.saturating_add(self.ahead),
                };
                waits.push((key.clone(), wait));
            }
            true
        });
        self.late += late;
        self.latest = latest;
        for (key, wait) in waits {
            self.waiting.waits.insert(key, instant(wait));
        }
        let source = self.timed.get_mut(&id).expect("a timed source");
        for (goes, key) in going {
            self.waiting.going.insert(leaving(id, &key), instant(goes));
            source.going.insert((goes, key));
        }
        taken
    }

    /// Notes what the groups that came wait for.
    fn note_groups(&mut self) {
        let Some((node, field, span, offset)) = self.until.groups else {
            return;
        };
        let wait = |group: &Held| -> Option<i128> {
            let Held::Struct(group) = group else {
                return None;
            };
            let Held::Struct(key) = &group[0] else {
                return None;
            };
            let at = time_of(&key[field].to_value())?;
            let closed = match span {
                // The key is the time moved by `offset`.
                Span::Instant => at.saturating_sub(offset).saturating_add(1),
                Span::Truncated(length) => end(at, length),
                Span::Sliding { size, .. } => end(at, size),
            };
            Some(closed.saturating_add(self.ahead))
        };
        match self.view.change_of(node) {
            Some(Change::Set(Held::List(groups))) => {
                let found = groups.iter();
                for (id, wait) in found.filter_map(|(id, _, group)| Some((id, wait(group)?))) {
                    self.waiting.waits.insert(id, instant(wait));
                }
            }
            Some(Change::List(list)) => {
                for (id, entry) in list.entries() {
                    if let Entry::Insert { value, .. } = entry {
                        if let Some(wait) = wait(value) {
                            self.waiting.waits.insert(id.clone(), instant(wait));
                        }
                    }
                }
            }
            _ => {}
        }
    }

    /// Notes the rows of each group, and what each session waits for. Gives
    /// the rows that are members of a group.
    fn note_sessions(&mut self) -> BTreeSet<Key> {
        let mut members = BTreeSet::new();
        let Some(sessions) = self.until.sessions else {
            return members;
        };
        let times = changed(self.view.change_of(sessions.times));
        for (group, row, time) in times {
            let key = group.join(&row);
            match time {
                Some(time) => {
                    if let Some(at) = time_of(&time.to_value()) {
                        self.waiting.members.insert(key, instant(at));
                        members.insert(row);
                    }
                }
                None => self.waiting.members.remove(&key),
            }
        }
        // A session's end, as it came or as it changed.
        for (group, session, found) in changed(self.view.change_of(sessions.node)) {
            let id = Key::tuple(&[group, session]);
            let Some(Held::Struct(fields)) = found else {
                self.waiting.waits.remove(&id);
                continue;
            };
            let Some(end) = time_of(&fields[1].to_value()) else {
                continue;
            };
            let wait = end.saturating_add(sessions.gap).saturating_add(1);
            self.waiting.waits.insert(id.clone(), instant(wait));
            let row = self.waiting.rows.get(When::After, &id);
            if let Some((place, _)) = row {
                self.queue.insert((wait, place, id));
            }
        }
        members
    }

    /// The rows of the sessions that are closed, taken from their groups.
    fn closed_rows(&mut self) -> Vec<(Key, Entry)> {
        let Some(sessions) = self.until.sessions else {
            return Vec::new();
        };
        let mut gone = Vec::new();
        for (id, wait) in all(&self.waiting.waits) {
            let Some(wait) = waiting(&wait).filter(|wait| *wait <= self.passed) else {
                continue;
            };
            // Its end; no row of the group after it is this near.
            let end = wait - sessions.gap - 1;
            let Some(group) = id.untuple().and_then(|parts| parts.into_iter().next()) else {
                continue;
            };
            for (key, at) in self.waiting.members.under(When::After, &group) {
                if waiting(&at).is_some_and(|at| at <= end) {
                    self.waiting.members.remove(&key);
                    if let Some(row) = key.strip_prefix(&group) {
                        gone.push((row, Entry::Remove));
                    }
                }
            }
        }
        gone
    }

    /// What the row `id` waits for: its own, or that of the group or session
    /// it is in, as a row of a flattened list is, however often flattened.
    fn wait(&self, id: &Key) -> Option<i128> {
        let of = |id: &Key| waiting(&self.waiting.waits.get(When::After, id)?);
        let mut id = id.clone();
        loop {
            if let Some(wait) = of(&id) {
                return Some(wait);
            }
            let parts = id.untuple()?;
            // A session is under its group and its own id.
            if self.until.sessions.is_some() && parts.len() > 2 {
                if let Some(wait) = of(&Key::tuple(&parts[..2])) {
                    return Some(wait);
                }
            }
            id = parts.into_iter().next()?;
        }
    }

    /// Keeps the result, and notes the rows that are new. While rows are taken
    /// out, only rows already given may change.
    fn follow(&mut self, change: &Change, leaving: bool) -> Result<(), ExecutionError> {
        let broken = |what: &str| {
            Err(ExecutionError(format!(
                "final rows: {what} as rows that nothing needs left"
            )))
        };
        let forgets = self.until.forgets();
        let rows = &self.waiting.rows;
        let is_given = |id: &Key| self.waiting.given.get(When::After, id).is_some();
        let mut came = Vec::new();
        match change {
            Change::List(list) => {
                for (id, entry) in list.entries() {
                    // A group forgotten goes from nowhere.
                    if forgets && matches!(entry, Entry::Remove) {
                        rows.remove(id);
                        continue;
                    }
                    // A row that is decided, and left out, stays out: what it
                    // looked at may go before it does, as where one log is on
                    // both sides of a match.
                    let decided = self.wait(id).is_none_or(|wait| wait <= self.passed);
                    if leaving && decided && !is_given(id) {
                        rows.remove(id);
                        continue;
                    }
                    // A row may take another place as its group's first
                    // member goes: it is the same row.
                    let moved = matches!(entry, Entry::Update { change: None, .. });
                    if leaving && !moved && !is_given(id) {
                        return broken("a row not given yet changed");
                    }
                    // While rows are taken out a row given changes with
                    // them; otherwise it never does.
                    let same_again = match entry {
                        Entry::Insert { value, .. } => rows
                            .get(When::After, id)
                            .is_some_and(|(_, was)| same(&was, value)),
                        _ => moved,
                    };
                    if !leaving && !same_again && is_given(id) {
                        return Err(changed_given());
                    }
                    match entry {
                        Entry::Insert { place, value } => {
                            let place = place.clone().unwrap_or_else(|| id.clone());
                            rows.insert(id.clone(), (place, value.clone()));
                            came.push(id.clone());
                        }
                        Entry::Remove => {
                            rows.remove(id);
                            self.waiting.given.remove(id);
                        }
                        Entry::Update { place, change } => {
                            let Some((was, mut value)) = rows.get(When::After, id) else {
                                return broken("a row given already, or none, changed");
                            };
                            if let Some(change) = change {
                                value = apply(&value, change)
                                    .map_err(|e| ExecutionError(e.to_string()))?;
                            }
                            if place.is_some() {
                                came.push(id.clone());
                            }
                            rows.insert(id.clone(), (place.clone().unwrap_or(was), value));
                        }
                    }
                }
            }
            Change::Set(Held::List(set)) if !leaving => {
                let mut kept = 0;
                for (id, _, value) in set.iter() {
                    if let Some((_, was)) = rows.get(When::After, &id).filter(|_| is_given(&id)) {
                        if !same(&was, value) {
                            return Err(changed_given());
                        }
                        kept += 1;
                    }
                }
                if kept != all(&self.waiting.given).len() {
                    return Err(changed_given());
                }
                for (id, _) in all(rows) {
                    rows.remove(&id);
                }
                for (id, place, value) in set.iter() {
                    rows.insert(id.clone(), (place, value.clone()));
                    came.push(id);
                }
            }
            _ => return broken("the result was replaced"),
        }
        for id in came {
            if is_given(&id) {
                continue;
            }
            let Some((place, _)) = rows.get(When::After, &id) else {
                continue;
            };
            let Some(wait) = self.wait(&id) else {
                return broken("a row came that nothing says the end of");
            };
            // Of a group that was closed already: it has been given.
            if forgets && wait <= self.passed {
                rows.remove(&id);
                self.late += 1;
                continue;
            }
            self.queue.insert((wait, place, id));
        }
        Ok(())
    }

    /// Steps the view; gives the rows that are members of a session's group.
    fn advance(
        &mut self,
        changes: Vec<(SourceId, SourceChange)>,
        leaving: bool,
    ) -> Result<BTreeSet<Key>, ExecutionError> {
        let stepped = self.view.step(changes)?;
        if let Some(error) = stepped.error {
            return Err(error);
        }
        let mut members = BTreeSet::new();
        if !leaving {
            self.note_groups();
            members = self.note_sessions();
        }
        match stepped.change {
            // An error that is no one row's: the list itself is one. Rows of
            // another log that are still to be read may take it away.
            Some(Change::Set(Held::Value(Value::Error(message)))) => {
                let since = self.error.as_ref().map_or(self.latest, |error| error.0);
                self.error = Some((since, message.to_string()));
            }
            Some(change) => {
                self.error = None;
                self.follow(&change, leaving)?;
            }
            None => {}
        }
        Ok(members)
    }

    /// Keeps where the closing is.
    fn keep_meta(&mut self) {
        let (since, message) = match &self.error {
            Some((since, message)) => (instant(*since), Value::Text(message.as_str().into())),
            None => (Value::Null, Value::Null),
        };
        let meta = Value::Struct(vec![
            instant(self.passed),
            Value::Int(self.count as i64),
            Value::Int(self.late as i64),
            Value::Bool(self.started),
            instant(self.latest),
            since,
            message,
        ]);
        if self.waiting.meta.get(When::After, &Key::empty()).as_ref() != Some(&meta) {
            self.waiting.meta.insert(Key::empty(), meta);
        }
    }

    /// The rows that are final now, after `changes` and with the watermarks at
    /// `passed`: the first time the whole list, then the rows that are new.
    pub fn step(
        &mut self,
        mut changes: Vec<(SourceId, SourceChange)>,
        passed: Passed,
    ) -> Result<Option<Change>, ExecutionError> {
        let mut taken = Vec::new();
        for (id, change) in &mut changes {
            if let SourceChange::Table(TableChange::Append { rows, .. }) = change {
                taken.extend(self.take_in(*id, rows));
            }
        }
        let members = self.advance(changes, false)?;

        // What the watermarks now pass is given, in that order.
        self.passed = self.passed.max(match passed {
            Passed::Nothing => ALWAYS,
            Passed::Time(time) => nanos(time),
            Passed::Everything => i128::MAX,
        });
        // Nothing is given while the list is an error. It stays one where all
        // that its rows could be read with has come.
        if let Some((since, message)) = &self.error {
            let all_come = since.saturating_add(self.ahead);
            if self.passed > all_come || self.passed == i128::MAX {
                return Err(ExecutionError(message.clone()));
            }
            self.keep_meta();
            return Ok(None);
        }

        let mut ready: Vec<Held> = Vec::new();
        while let Some((wait, _, _)) = self.queue.first() {
            if *wait > self.passed {
                break;
            }
            let (wait, _, id) = self.queue.pop_first().expect("a row that waits");
            // It may wait longer by now, as a row in a session that goes on.
            if self.wait(&id) != Some(wait) {
                let later = self.wait(&id).filter(|later| *later > wait);
                let row = self.waiting.rows.get(When::After, &id);
                if let (Some(later), Some((place, _))) = (later, row) {
                    self.queue.insert((later, place, id));
                }
                continue;
            }
            // It may be gone again, or given already.
            let Some((_, row)) = self.waiting.rows.get(When::After, &id) else {
                continue;
            };
            if self.until.forgets() {
                self.waiting.rows.remove(&id);
            } else if self.waiting.given.get(When::After, &id).is_none() {
                self.waiting.given.insert(id, ());
            } else {
                continue;
            }
            match first_error(&row.to_value()) {
                Some(message) => self.errors.push(message.to_string()),
                None => ready.push(row),
            }
        }

        // The groups that are closed are forgotten.
        if let (true, Some((group, ..))) = (self.until.forgets(), self.until.groups) {
            for (id, wait) in all(&self.waiting.waits) {
                if waiting(&wait).is_some_and(|wait| wait <= self.passed) {
                    self.view.forget(group, &id);
                    self.waiting.waits.remove(&id);
                }
            }
        }

        // The source rows that nothing open reads any more go.
        let mut gone = Vec::new();
        let mut closed = self.closed_rows();
        // Rows that are in no group, as those filtered out, are done with.
        let outside = taken.into_iter().filter(|row| !members.contains(row));
        closed.extend(outside.map(|row| (row, Entry::Remove)));
        closed.sort_by(|a, b| a.0.cmp(&b.0));
        if let Some(change) = ListChange::build(closed) {
            gone.push((self.until.anchor, SourceChange::Change(change)));
        }
        for (&id, source) in &mut self.timed {
            let mut entries = Vec::new();
            while let Some((goes, _)) = source.going.first() {
                if *goes > self.passed {
                    break;
                }
                let (_, key) = source.going.pop_first().expect("a row that goes");
                self.waiting.going.remove(&leaving(id, &key));
                entries.push((key, Entry::Remove));
            }
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            if self.until.forgets() {
                let ids = entries.into_iter().map(|(id, _)| id).collect();
                self.view.forget_rows(id, ids)?;
            } else if let Some(change) = ListChange::build(entries) {
                gone.push((id, SourceChange::Change(change)));
            }
        }
        if !gone.is_empty() {
            self.advance(gone, true)?;
        }
        // What the groups and rows that left waited for is not needed again.
        for (id, wait) in all(&self.waiting.waits) {
            let over = waiting(&wait).is_some_and(|wait| wait <= self.passed);
            if over && self.waiting.rows.get(When::After, &id).is_none() {
                self.waiting.waits.remove(&id);
            }
        }

        let first = !std::mem::replace(&mut self.started, true);
        let from = self.count;
        self.count += ready.len();
        self.keep_meta();
        if first {
            return Ok(Some(Change::Set(Held::List(Rows::from_items(ready)))));
        }
        let entries = ready.into_iter().enumerate().map(|(at, value)| {
            let entry = Entry::Insert { place: None, value };
            (Key::index(from + at), entry)
        });
        Ok(ListChange::build(entries.collect()))
    }
}

impl Closing {
    pub(crate) fn view(&self) -> &View {
        &self.view
    }

    /// `View::note_changes`, and what waits.
    pub fn note_changes(&mut self) {
        self.view.note_changes();
        for (_, table) in self.waiting.tables() {
            table.note();
        }
    }

    /// The entries that differ since this was last asked.
    pub fn changes(&mut self) -> Vec<Differs> {
        let mut out = self.view.changes();
        for (name, table) in self.waiting.tables() {
            out.extend(table.changes().into_iter().map(|(key, value)| Differs {
                node: name.to_string(),
                key: key.as_bytes().to_vec(),
                value: value.map(|value| encode(|w| w.value(&value))),
            }));
        }
        out
    }

    /// Makes a view that has not stepped hold what was saved of one.
    pub fn load(&mut self, entries: Vec<Stored>) -> Result<(), ExecutionError> {
        let unfit = |node: &str| {
            ExecutionError(format!(
                "the state does not fit the view: an entry of {node}"
            ))
        };
        let (own, views): (Vec<Stored>, Vec<Stored>) = entries
            .into_iter()
            .partition(|(node, ..)| node.starts_with("final."));
        self.view.load(views)?;
        let tables = self.waiting.tables();
        for (node, key, value) in own {
            let found = tables.iter().find(|(name, _)| *name == node);
            let (_, table) = found.ok_or_else(|| unfit(&node))?;
            let value = decode(&value, bytes::Reader::value).ok_or_else(|| unfit(&node))?;
            table
                .load(Key::stored(&key), value)
                .ok_or_else(|| unfit(&node))?;
        }

        // What is derived from them.
        if let Some(Value::Struct(meta)) = self.waiting.meta.get(When::After, &Key::empty()) {
            if let [passed, Value::Int(count), Value::Int(late), Value::Bool(started), latest, since, message] =
                meta.as_slice()
            {
                self.passed = waiting(passed).ok_or_else(|| unfit("final.meta"))?;
                self.count = *count as usize;
                self.late = *late as u64;
                self.started = *started;
                self.latest = waiting(latest).ok_or_else(|| unfit("final.meta"))?;
                if let (Some(since), Value::Text(message)) = (waiting(since), message) {
                    self.error = Some((since, message.to_string()));
                }
            }
        }
        for (&id, source) in &mut self.timed {
            let prefix = Key::index(id.0);
            for (key, goes) in self.waiting.going.under(When::After, &prefix) {
                let row = key
                    .strip_prefix(&prefix)
                    .ok_or_else(|| unfit("final.going"))?;
                let goes = waiting(&goes).ok_or_else(|| unfit("final.going"))?;
                source.going.insert((goes, row));
            }
        }
        for (id, (place, _)) in all(&self.waiting.rows) {
            if self.waiting.given.get(When::After, &id).is_none() {
                let wait = self.wait(&id).ok_or_else(|| unfit("final.waits"))?;
                self.queue.insert((wait, place, id));
            }
        }
        Ok(())
    }
}

impl View {
    /// What the node's last step changed, where that is kept.
    pub(super) fn change_of(&self, node: NodeId) -> Option<&Change> {
        self.changes[node.index()].as_ref()
    }
}
