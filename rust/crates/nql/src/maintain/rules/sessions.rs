//! `sessions`: per row of `K`, the elements in the order of their times and
//! then their places, and the runs that no pause longer than the gap breaks.
//! A session's id and place is its start; an element's in `value` is its own
//! id and where it stands in that order.
//!
//! An element that comes or goes changes only the sessions next to its time,
//! found by the order, however many elements they hold. While a time holds an
//! error the list is that error.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use super::ordered::{changed_ids, Failures};
use super::{entry, extend, idle, navigate, rows, way};
use super::{At, Forward, Keeping, Look, Rule, Updated, When};
use crate::change::{diff, Change, Entry, Held, Key, ListChange, Step};
use crate::maintain::motion::{per_row, Motion};
use crate::maintain::tables::{path_key, Kept, Saved, Table};
use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::plan::ops::Operation;
use crate::stdlib::sessions::{ends, time_of};
use crate::types::time::Timestamp;
use crate::types::ty::{list_depth, strip, NqlType};
use crate::types::value::Value;

/// The fields of a session.
const START: u32 = 0;
const END: u32 = 1;
const VALUE: u32 = 2;

pub(super) struct Sessions {
    depth: usize,
    /// The input, then the times.
    inputs: [NodeId; 2],
    /// Seconds.
    gap: i64,
    element: NqlType,
    /// The row's path, the time and the element's place: its id and time.
    order: Table<(Key, Held)>,
    /// The row's path and the start: the end's time, and both as they are
    /// written.
    sessions: Table<(Key, Held)>,
    /// By the element's place.
    errors: Failures,
    /// Nothing is asked for after its step.
    idle: bool,
    /// The sessions this step touched, by the row's path and the start.
    touched: RefCell<BTreeMap<Key, Members>>,
}

/// What a step did to the members of one session.
#[derive(Default)]
struct Members {
    /// Those that came to it, left it or changed.
    ids: BTreeSet<Key>,
    /// It was made or removed as a whole, so that any may have.
    whole: bool,
}

/// One session, as the table holds it.
struct Session {
    start: Key,
    end: Key,
    /// The start and the end.
    written: (Value, Value),
}

/// The time of an element that is in the order.
fn instant(value: &Value) -> Timestamp {
    time_of(value).expect("a time in the order")
}

impl Sessions {
    pub fn new(plan: &Plan, node: NodeId) -> Sessions {
        let NodeKind::Apply {
            operation: Operation::Sessions { gap },
            arguments,
            depth,
        } = plan.kind(node)
        else {
            panic!("not sessions");
        };
        assert_eq!(list_depth(plan.ty(node)), depth + 1, "a list per row");
        Sessions {
            depth: *depth,
            inputs: [arguments[0], arguments[1]],
            gap: *gap,
            element: strip(plan.ty(node), *depth).clone(),
            order: Table::default(),
            sessions: Table::default(),
            errors: Failures::default(),
            idle: false,
            touched: RefCell::default(),
        }
    }

    fn time(&self, row: &[Step], id: &Key, look: &Look, when: When) -> Value {
        let element = extend(row, &[Step::Id(id.clone())]);
        look.get(self.inputs[1], &element, when).to_value()
    }

    /// Where the element `id` stands in the order, after the row's path; None
    /// where it is not there or its time is an error.
    fn stands(&self, at: At, id: &Key, look: &Look, when: When) -> Option<(Key, Key)> {
        let row = way(at.row);
        let place = look.place(self.inputs[0], &row, id, when)?;
        let time = self.time(&row, id, look, when);
        time_of(&time).ok()?;
        let time = Key::of_value(&time);
        let stands = time.join(&place);
        Some((time, stands))
    }

    /// The session that starts at `start`.
    fn session(&self, at: At, start: &Key, when: When) -> Option<Session> {
        let found = self.sessions.get(when, &path_key(at.row).join(start))?;
        Some(session(start.clone(), found))
    }

    /// The last session that starts no later than `time`.
    fn at_or_before(&self, at: At, time: &Key) -> Option<Session> {
        let row = path_key(at.row);
        let last = row.join(time);
        let (key, found) = self.sessions.last_between(When::After, &row, &last)?;
        let start = key.strip_prefix(&row).expect("under the row");
        Some(session(start, found))
    }

    /// The first session that starts after `time`.
    fn after(&self, at: At, time: &Key) -> Option<Session> {
        let row = path_key(at.row);
        let first = row.join(time).after_all();
        let (key, found) = self
            .sessions
            .first_between(When::After, &first, &row.after_all())?;
        let start = key.strip_prefix(&row).expect("under the row");
        Some(session(start, found))
    }

    /// Writes the session from `start` to `end`.
    fn write(&self, at: At, start: (&Key, &Value), end: (&Key, &Value)) {
        let written =
            Held::Struct(vec![Held::Value(start.1.clone()), Held::Value(end.1.clone())].into());
        let key = path_key(at.row).join(start.0);
        self.sessions.insert(key, (end.0.clone(), written));
    }

    /// The order's entries from the time `first` to the time `last`, as ids
    /// and where they stand.
    fn members_between(&self, at: At, first: &Key, last: &Key, when: When) -> Vec<(Key, Key)> {
        let row = path_key(at.row);
        let first = row.join(first);
        let last = row.join(last).after_all();
        let entries = self.order.between(when, &first, &last).into_iter();
        entries
            .map(|(key, (id, _))| (id, place(&key.strip_prefix(&row).expect("under the row"))))
            .collect()
    }

    fn members(&self, at: At, start: &Key, when: When) -> Vec<(Key, Key)> {
        let session = self.session(at, start, when).expect("a session");
        self.members_between(at, start, &session.end, when)
    }

    /// Notes that the session at `start` is touched.
    fn touch<'t>(
        &self,
        touched: &'t mut BTreeMap<Key, Members>,
        at: At,
        start: &Key,
    ) -> &'t mut Members {
        touched.entry(path_key(at.row).join(start)).or_default()
    }

    /// Writes the sessions of a row whose order is whole.
    fn write_all(&self, at: At) {
        let row = path_key(at.row);
        let mut open: Option<(Value, Value)> = None;
        let write = |(start, end): &(Value, Value)| {
            let keys = (Key::of_value(start), Key::of_value(end));
            self.write(at, (&keys.0, start), (&keys.1, end));
        };
        for (_, (_, time)) in self.order.under(When::After, &row) {
            let time = time.to_value();
            match &mut open {
                Some((_, last)) if !ends(instant(last), instant(&time), self.gap) => *last = time,
                _ => {
                    if let Some(done) = open.replace((time.clone(), time)) {
                        write(&done);
                    }
                }
            }
        }
        if let Some(done) = open {
            write(&done);
        }
    }

    /// Puts the element `id`, at `place` and of the time `written`, in the
    /// order and in the session it extends, joins or opens.
    fn add(
        &self,
        at: At,
        id: Key,
        place: &Key,
        written: Value,
        touched: &mut BTreeMap<Key, Members>,
    ) {
        let time = match time_of(&written) {
            Ok(time) => time,
            Err(error) => return self.errors.note(at, place, error),
        };
        let key = Key::of_value(&written);
        let entry = (id.clone(), Held::Value(written.clone()));
        self.order
            .insert(path_key(at.row).join(&key).join(place), entry);

        let near = |last: &Value, next: Timestamp| !ends(instant(last), next, self.gap);
        let before = self.at_or_before(at, &key);
        let next = self.after(at, &key);
        match before.filter(|before| near(&before.written.1, time)) {
            Some(before) => {
                // The end is the later of the two; a later session can be
                // near enough to it now.
                let (mut end, mut last) = match time > instant(&before.written.1) {
                    true => (key, written),
                    false => (before.end.clone(), before.written.1.clone()),
                };
                let joined = next.filter(|next| near(&last, instant(&next.written.0)));
                if let Some(next) = joined {
                    let came = self.members_between(at, &next.start, &next.end, When::After);
                    let members = self.touch(touched, at, &before.start);
                    members.ids.extend(came.into_iter().map(|(id, _)| id));
                    self.sessions.remove(&path_key(at.row).join(&next.start));
                    self.touch(touched, at, &next.start).whole = true;
                    (end, last) = (next.end, next.written.1);
                }
                self.write(at, (&before.start, &before.written.0), (&end, &last));
                self.touch(touched, at, &before.start).ids.insert(id);
            }
            None => {
                // The next session starts here now, or this is one alone.
                let joined = next.filter(|next| !ends(time, instant(&next.written.0), self.gap));
                let (end, last) = match joined {
                    Some(next) => {
                        self.sessions.remove(&path_key(at.row).join(&next.start));
                        self.touch(touched, at, &next.start).whole = true;
                        (next.end, next.written.1)
                    }
                    None => (key.clone(), written.clone()),
                };
                self.write(at, (&key, &written), (&end, &last));
                self.touch(touched, at, &key).whole = true;
            }
        }
    }

    /// Takes the element `id`, which stands at `stands` with the time `time`,
    /// out of the order and of its session, which shrinks, splits or goes.
    fn take(
        &self,
        at: At,
        id: Key,
        time: &Key,
        stands: &Key,
        touched: &mut BTreeMap<Key, Members>,
    ) {
        let row = path_key(at.row);
        self.order.remove(&row.join(stands));
        let session = self.at_or_before(at, time).expect("the element's session");
        self.touch(touched, at, &session.start).ids.insert(id);

        // Another of the same time holds the session as it was.
        let same = row.join(time);
        if self.order.first_under(When::After, &same).is_some() {
            return;
        }

        // The elements next to it in the session, by their times.
        let entry_time = |(key, (_, time)): (Key, (Key, Held))| {
            let stands = key.strip_prefix(&row).expect("under the row");
            let time = time.to_value();
            (Key::of_value(&time), time, stands)
        };
        let first = row.join(&session.start);
        let last = row.join(&session.end).after_all();
        let before = self.order.last_between(When::After, &first, &same);
        let before = before.map(entry_time);
        let next = self
            .order
            .first_between(When::After, &same.after_all(), &last);
        let next = next.map(entry_time);

        let (start, end) = (&session.written.0, &session.written.1);
        match (before, next) {
            (None, None) => {
                self.sessions.remove(&row.join(&session.start));
                self.touch(touched, at, &session.start).whole = true;
            }
            (None, Some((key, written, _))) => {
                self.sessions.remove(&row.join(&session.start));
                self.touch(touched, at, &session.start).whole = true;
                self.write(at, (&key, &written), (&session.end, end));
                self.touch(touched, at, &key).whole = true;
            }
            (Some((key, written, _)), None) => {
                self.write(at, (&session.start, start), (&key, &written));
            }
            (Some((left, last, _)), Some((right, first, _))) => {
                if !ends(instant(&last), instant(&first), self.gap) {
                    return;
                }
                let gone = self.members_between(at, &right, &session.end, When::After);
                let members = self.touch(touched, at, &session.start);
                members.ids.extend(gone.into_iter().map(|(id, _)| id));
                self.write(at, (&session.start, start), (&left, &last));
                self.write(at, (&right, &first), (&session.end, end));
                self.touch(touched, at, &right).whole = true;
            }
        }
    }

    fn element_at(&self, at: At, id: &Key, look: &Look, when: When) -> Held {
        let element = extend(&way(at.row), &[Step::Id(id.clone())]);
        look.get(self.inputs[0], &element, when)
    }

    fn value_of(&self, at: At, start: &Key, look: &Look, when: When) -> Held {
        let members = self.members(at, start, when).into_iter();
        Held::List(rows(
            members
                .map(|(id, stands)| {
                    let value = self.element_at(at, &id, look, when);
                    (id, stands, value)
                })
                .collect(),
        ))
    }

    fn built(&self, at: At, start: &Key, look: &Look, when: When) -> Held {
        let session = self.session(at, start, when).expect("a session");
        let fields = [
            Held::Value(session.written.0),
            Held::Value(session.written.1),
            self.value_of(at, start, look, when),
        ];
        Held::Struct(fields.into())
    }

    /// Where `id` is in the session at `start`, where it is one of its
    /// members.
    fn within(&self, at: At, start: &Key, id: &Key, look: &Look, when: When) -> Option<Key> {
        let session = self.session(at, start, when)?;
        let (time, stands) = self.stands(at, id, look, when)?;
        let inside = *start <= time && time <= session.end;
        inside.then(|| place(&stands))
    }
}

/// A member's place in `value`, from where it stands in the order: one
/// component, as every place is.
fn place(stands: &Key) -> Key {
    Key::tuple(&stands.components())
}

fn session(start: Key, (end, written): (Key, Held)) -> Session {
    let Held::Struct(fields) = written else {
        panic!("a session's ends");
    };
    let written = (fields[0].to_value(), fields[1].to_value());
    Session {
        start,
        end,
        written,
    }
}

impl Rule for Sessions {
    fn keeping(&self) -> Option<(&'static str, Keeping)> {
        (!self.idle).then_some(("every element's place in time", Keeping::Elements))
    }

    /// Sessions come, go and change wherever the elements' times put them.
    fn motion(&self, inputs: &[&Motion]) -> Option<Motion> {
        Some(per_row(inputs, self.depth, &|row| {
            let changes = row.iter().any(|input| input.changes());
            Motion::shaped(&self.element, changes)
        }))
    }

    fn settle(&mut self, inputs: &[&Motion], needed: bool) {
        let disturbed = inputs.iter().any(|input| input.disturbs(self.depth));
        self.idle = idle(inputs, self.depth, needed);
        self.errors.least = !disturbed;
    }

    fn end(&self) {
        self.touched.borrow_mut().clear();
        if self.idle {
            self.order.clear();
            self.sessions.clear();
        }
    }

    fn kept(&self) -> Kept {
        self.order.kept() + self.sessions.kept() + self.errors.kept()
    }

    fn depth(&self) -> usize {
        self.depth
    }

    fn inputs(&self) -> &[NodeId] {
        &self.inputs
    }

    fn chooses(&self) -> Vec<NodeId> {
        vec![self.inputs[1]]
    }

    fn rows_of(&self) -> &[usize] {
        &[0, 1]
    }

    fn skips_absent(&self) -> bool {
        true
    }

    fn keeps(&self) -> bool {
        true
    }

    fn tables(&self) -> Vec<(&'static str, Saved<'_>)> {
        vec![
            ("order", Saved::Helds(&self.order)),
            ("sessions", Saved::Helds(&self.sessions)),
            ("errors", self.errors.saved()),
        ]
    }

    fn begin(&self) {
        self.order.begin();
        self.sessions.begin();
        self.errors.begin();
        self.touched.borrow_mut().clear();
    }

    fn value(&self, at: At, look: &Look, when: When) -> Held {
        if let Some(error) = self.errors.first(at, when) {
            return Held::Value(error);
        }
        let sessions = self.ids(at, &[], look, when).into_iter();
        Held::List(rows(
            sessions
                .map(|(start, place)| {
                    let value = self.built(at, &start, look, when);
                    (start, place, value)
                })
                .collect(),
        ))
    }

    fn forward(&self, at: At, rest: &[Step], _look: &Look, _when: When) -> Option<Forward> {
        let [Step::Id(_), Step::Field(VALUE), Step::Id(id), inside @ ..] = rest else {
            return None;
        };
        let element = extend(&way(at.row), &[Step::Id(id.clone())]);
        Some(Forward::Value(self.inputs[0], extend(&element, inside)))
    }

    fn absent(&self, at: At, rest: &[Step], look: &Look, when: When) -> Option<Value> {
        match rest {
            [] => self.errors.first(at, when),
            [_] | [_, Step::Field(VALUE)] => None,
            _ => super::absence(&self.part(at, rest, look, when)),
        }
    }

    fn part(&self, at: At, rest: &[Step], look: &Look, when: When) -> Held {
        let Some((Step::Id(start), rest)) = rest.split_first() else {
            return look.row(self, at, when);
        };
        let written = || self.session(at, start, when).expect("a session").written;
        match rest {
            [] => self.built(at, start, look, when),
            [Step::Field(START)] => Held::Value(written().0),
            [Step::Field(END)] => Held::Value(written().1),
            [Step::Field(_)] => self.value_of(at, start, look, when),
            [Step::Field(_), Step::Id(id), inside @ ..] => {
                navigate(&self.element_at(at, id, look, when), inside).clone()
            }
            other => panic!("no {other:?} in a session"),
        }
    }

    fn ids(&self, at: At, rest: &[Step], look: &Look, when: When) -> Vec<(Key, Key)> {
        match rest {
            [] => {
                let row = path_key(at.row);
                let entries = self.sessions.under(when, &row).into_iter();
                entries
                    .map(|(key, _)| {
                        let start = key.strip_prefix(&row).expect("under the row");
                        (start.clone(), start)
                    })
                    .collect()
            }
            [Step::Id(start), Step::Field(VALUE)] => self.members(at, start, when),
            _ => super::listed(&self.part(at, rest, look, when)),
        }
    }

    fn place(&self, at: At, rest: &[Step], id: &Key, look: &Look, when: When) -> Option<Key> {
        match rest {
            [] => self.session(at, id, when).map(|session| session.start),
            [Step::Id(start), Step::Field(VALUE)] => self.within(at, start, id, look, when),
            _ => match self.part(at, rest, look, when) {
                Held::List(rows) => rows.place(id),
                _ => None,
            },
        }
    }

    fn insert(&self, at: At, look: &Look) -> Held {
        let row = way(at.row);
        let Held::List(times) = look.get(self.inputs[1], &row, When::After) else {
            panic!("the times of sessions are a list");
        };
        // The order, whole.
        for (id, place) in look.ids(self.inputs[0], &row, When::After) {
            let written = times.get(&id).expect("a time per element").to_value();
            match time_of(&written) {
                Ok(_) => {
                    let key = path_key(at.row).join(&Key::of_value(&written)).join(&place);
                    self.order.insert(key, (id, Held::Value(written)));
                }
                Err(error) => self.errors.note(at, &place, error),
            }
        }

        // The sessions, in one pass over it.
        self.write_all(at);
        look.row(self, at, When::After)
    }

    fn update(&self, at: At, changes: &[Option<&Change>], look: &Look) -> Updated {
        let changed = changed_ids(changes);
        let before = self.errors.first(at, When::Before);
        let row = way(at.row);
        let mut touched = self.touched.borrow_mut();
        let mut rows_touched = BTreeMap::new();

        // An element that stands where it stood only changes inside; every
        // other one is taken out before any is put in, as places are taken
        // over.
        let mut put = Vec::new();
        for id in changed {
            let was = self.stands(at, &id, look, When::Before);
            let is = self.stands(at, &id, look, When::After);
            if let Some((time, stands)) = &was {
                if is.as_ref() == Some(&(time.clone(), stands.clone())) {
                    let session = self.at_or_before(at, time).expect("the element's session");
                    let members = self.touch(&mut rows_touched, at, &session.start);
                    members.ids.insert(id);
                    continue;
                }
                self.take(at, id.clone(), time, stands, &mut rows_touched);
            }
            if let Some(place) = look.place(self.inputs[0], &row, &id, When::Before) {
                self.errors.forget(at, &place);
            }
            put.push(id);
        }
        for id in put {
            if let Some(place) = look.place(self.inputs[0], &row, &id, When::After) {
                let time = self.time(&row, &id, look, When::After);
                self.add(at, id, &place, time, &mut rows_touched);
            }
        }

        let prefix = path_key(at.row);
        let starts = rows_touched
            .keys()
            .map(|key| key.strip_prefix(&prefix).expect("under the row"))
            .collect();
        touched.append(&mut rows_touched);
        drop(touched);
        self.errors.updated(self, at, look, before, starts)
    }

    fn remove(&self, at: At, _look: &Look) {
        self.order.remove_under(&path_key(at.row));
        self.sessions.remove_under(&path_key(at.row));
        self.errors.remove(at);
    }

    fn element_change(
        &self,
        at: At,
        start: &Key,
        changes: &[Option<&Change>],
        look: &Look,
    ) -> Option<Change> {
        // The members that came, left, or stayed and changed or moved.
        let touched = self.touched.borrow();
        let members = touched.get(&path_key(at.row).join(start)).expect("touched");
        let mut ids = members.ids.clone();
        if members.whole {
            for when in [When::Before, When::After] {
                ids.extend(self.members(at, start, when).into_iter().map(|(id, _)| id));
            }
        }
        let entries = ids
            .into_iter()
            .filter_map(|id| {
                let was = self.within(at, start, &id, look, When::Before);
                let is = self.within(at, start, &id, look, When::After);
                let change = match (was, is) {
                    (None, None) => return None,
                    (Some(_), None) => Entry::Remove,
                    (None, Some(place)) => Entry::Insert {
                        place: Some(place),
                        value: self.element_at(at, &id, look, When::After),
                    },
                    (Some(was), Some(is)) => Entry::Update {
                        place: (was != is).then_some(is),
                        change: match entry(changes[0], &id) {
                            Some(Entry::Update { change, .. }) => change.clone(),
                            Some(_) => {
                                Some(Change::Set(self.element_at(at, &id, look, When::After)))
                            }
                            None => None,
                        },
                    },
                };
                let unchanged = matches!(
                    change,
                    Entry::Update {
                        place: None,
                        change: None
                    }
                );
                (!unchanged).then_some((id, change))
            })
            .collect();

        let written = |when| self.session(at, start, when).expect("a session").written;
        let (was, is) = (written(When::Before), written(When::After));
        let fields = [
            (START, diff(&Held::Value(was.0), &Held::Value(is.0))),
            (END, diff(&Held::Value(was.1), &Held::Value(is.1))),
            (VALUE, ListChange::build(entries)),
        ];
        Change::fields(
            fields
                .into_iter()
                .filter_map(|(field, change)| Some((field, change?)))
                .collect(),
        )
    }
}
