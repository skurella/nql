//! A view that gives each row of its result once, when it is final, and then
//! keeps nothing for it.
//!
//! The view is kept current as any other. When a watermark passes what a row
//! waits for, the row is given. Then the source rows that no row still open
//! can read are taken from the view, which drops what it kept for them.

use std::collections::{BTreeMap, BTreeSet};

use super::finality::{Span, Until};
use super::sources::{SourceChange, SourceId, SourceInfo};
use super::view::View;
use crate::change::{apply, Change, Entry, Held, Key, ListChange, Rows};
use crate::error::ExecutionError;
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

/// A view that gives final rows.
pub struct Closing {
    view: View,
    until: Until,
    /// How long after its time a row of the anchor can still be changed by
    /// another source's rows.
    ahead: i128,
    timed: BTreeMap<SourceId, Timed>,
    /// The whole result of the view: the rows open, and those given whose
    /// source rows are not gone.
    result: Held,
    given: BTreeSet<Key>,
    /// What each open row waits for: a group by its id, or a row by its own.
    waits: BTreeMap<Key, i128>,
    /// The open rows, by what they wait for and then their places.
    queue: BTreeSet<(i128, Key, Key)>,
    passed: i128,
    count: usize,
    started: bool,
    /// Rows that came after what they belong to was given.
    late: u64,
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
            ahead: ahead.unwrap_or(0),
            until,
            timed,
            result: Held::List(Rows::from_keyed([])),
            given: BTreeSet::new(),
            waits: BTreeMap::new(),
            queue: BTreeSet::new(),
            passed: ALWAYS,
            count: 0,
            started: false,
            late: 0,
        }
    }

    pub fn sources(&self) -> impl Iterator<Item = SourceInfo<'_>> {
        self.view.sources()
    }

    /// Rows that came after the rows they belong to were given, and were left
    /// out.
    pub fn late(&self) -> u64 {
        self.late
    }

    /// What is kept, as entries: the view's, and the rows that wait.
    pub fn kept(&self) -> usize {
        let view: usize = self.view.kept().iter().map(|(_, n, _)| n).sum();
        let going: usize = self.timed.values().map(|t| t.going.len()).sum();
        let held = match &self.result {
            Held::List(rows) => rows.len(),
            _ => 0,
        };
        view + going + held + self.given.len() + self.waits.len() + self.queue.len()
    }

    /// When the anchor's row of the time `at` can go: when the last row or
    /// group it is in is final.
    fn anchor_goes(&self, at: i128) -> i128 {
        let after = |end: i128| end.saturating_add(self.ahead);
        match self.until.groups {
            None if self.until.matched.is_empty() => ALWAYS,
            None => after(at),
            Some((_, _, span, _)) => after(match span {
                Span::Instant => at.saturating_add(1),
                Span::Truncated(length) => end(nanos(timestamp(at).floor(length)), length),
                Span::Sliding { size, every } => end(nanos(timestamp(at).floor(every)), size),
            }),
        }
    }

    /// When the row of `source` at `at` can go; None: never.
    fn goes(&self, source: &Timed, at: i128) -> Option<i128> {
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
    fn take_in(&mut self, id: SourceId, rows: &mut Vec<(Key, Value)>) {
        let Some(source) = self.timed.get(&id) else {
            return;
        };
        let mut going = Vec::new();
        let mut waits = Vec::new();
        let mut late = 0;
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
            if let Some(goes) = goes {
                going.push((goes, key.clone()));
            }
            if source.anchor && self.until.groups.is_none() {
                let wait = match self.until.matched.is_empty() {
                    true => ALWAYS,
                    false => at.saturating_add(self.ahead),
                };
                waits.push((key.clone(), wait));
            }
            true
        });
        self.late += late;
        self.waits.extend(waits);
        let source = self.timed.get_mut(&id).expect("a timed source");
        source.going.extend(going);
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
                let found = found.filter_map(|(id, _, group)| Some((id, wait(group)?)));
                self.waits.extend(found);
            }
            Some(Change::List(list)) => {
                for (id, entry) in list.entries() {
                    if let Entry::Insert { value, .. } = entry {
                        if let Some(wait) = wait(value) {
                            self.waits.insert(id.clone(), wait);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    /// What the row `id` waits for: its own, or that of the group it is in,
    /// as a row of a flattened list is.
    fn wait(&self, id: &Key) -> Option<i128> {
        let own = self.waits.get(id).copied();
        own.or_else(|| self.waits.get(id.untuple()?.first()?).copied())
    }

    /// Keeps the result, and notes the rows that are new. While rows are taken
    /// out, only rows already given may change.
    fn follow(&mut self, change: &Change, leaving: bool) -> Result<(), ExecutionError> {
        let broken = |what: &str| {
            Err(ExecutionError(format!(
                "final rows: {what} as rows that nothing needs left"
            )))
        };
        let mut came = Vec::new();
        match change {
            Change::List(list) => {
                for (id, entry) in list.entries() {
                    if leaving && !self.given.contains(id) {
                        return broken("a row not given yet changed");
                    }
                    let again = !matches!(entry, Entry::Insert { .. });
                    if !leaving && again && self.given.contains(id) {
                        return Err(ExecutionError(
                            "final rows: a row given already changed".to_string(),
                        ));
                    }
                    match entry {
                        Entry::Insert { .. } => came.push(id.clone()),
                        Entry::Remove => {
                            self.given.remove(id);
                        }
                        Entry::Update { place: Some(_), .. } => came.push(id.clone()),
                        Entry::Update { .. } => {}
                    }
                }
            }
            Change::Set(Held::List(all)) if !leaving => {
                came.extend(all.iter().map(|(id, _, _)| id));
            }
            _ => return broken("the result was replaced"),
        }
        self.result = apply(&self.result, change).map_err(|e| ExecutionError(e.to_string()))?;
        let Held::List(rows) = &self.result else {
            return broken("the result is not a list");
        };
        for id in came {
            if self.given.contains(&id) {
                continue;
            }
            let Some(place) = rows.place(&id) else {
                continue;
            };
            let Some(wait) = self.wait(&id) else {
                return broken("a row came that nothing says the end of");
            };
            self.queue.insert((wait, place, id));
        }
        Ok(())
    }

    fn advance(
        &mut self,
        changes: Vec<(SourceId, SourceChange)>,
        leaving: bool,
    ) -> Result<(), ExecutionError> {
        let stepped = self.view.step(changes)?;
        if let Some(error) = stepped.error {
            return Err(error);
        }
        if !leaving {
            self.note_groups();
        }
        match stepped.change {
            Some(change) => self.follow(&change, leaving),
            None => Ok(()),
        }
    }

    /// The rows that are final now, after `changes` and with the watermarks at
    /// `passed`: the first time the whole list, then the rows that are new.
    pub fn step(
        &mut self,
        mut changes: Vec<(SourceId, SourceChange)>,
        passed: Passed,
    ) -> Result<Option<Change>, ExecutionError> {
        for (id, change) in &mut changes {
            if let SourceChange::Table(TableChange::Append { rows, .. }) = change {
                self.take_in(*id, rows);
            }
        }
        self.advance(changes, false)?;

        // What the watermarks now pass is given, in that order.
        self.passed = self.passed.max(match passed {
            Passed::Nothing => ALWAYS,
            Passed::Time(time) => nanos(time),
            Passed::Everything => i128::MAX,
        });
        let mut ready = Vec::new();
        while let Some((wait, _, _)) = self.queue.first() {
            if *wait > self.passed {
                break;
            }
            let (_, _, id) = self.queue.pop_first().expect("a row that waits");
            let Held::List(rows) = &self.result else {
                unreachable!("the result is a list");
            };
            // It may be gone again, or given already.
            let Some(row) = rows.get(&id) else {
                continue;
            };
            if self.given.insert(id) {
                ready.push(row.clone());
            }
        }

        // The source rows that nothing open reads any more go.
        let mut gone = Vec::new();
        for (&id, source) in &mut self.timed {
            let mut entries = Vec::new();
            while let Some((goes, _)) = source.going.first() {
                if *goes > self.passed {
                    break;
                }
                let (_, key) = source.going.pop_first().expect("a row that goes");
                entries.push((key, Entry::Remove));
            }
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            if let Some(change) = ListChange::build(entries) {
                gone.push((id, SourceChange::Change(change)));
            }
        }
        if !gone.is_empty() {
            self.advance(gone, true)?;
        }
        // What the groups and rows that left waited for is not needed again.
        let passed = self.passed;
        let held = |id: &Key| match &self.result {
            Held::List(rows) => rows.get(id).is_some(),
            _ => false,
        };
        self.waits.retain(|id, wait| *wait > passed || held(id));

        let first = !std::mem::replace(&mut self.started, true);
        let from = self.count;
        self.count += ready.len();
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

impl View {
    /// What the node's last step changed, where that is kept.
    pub(super) fn change_of(&self, node: NodeId) -> Option<&Change> {
        self.changes[node.index()].as_ref()
    }
}
