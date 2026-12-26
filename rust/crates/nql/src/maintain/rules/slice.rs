//! A slice, and `xs[i]`: the elements at some positions of the input. Both
//! keep the input's ids by place, and find a position from the nearer end, so
//! that a window near an end costs the window and not the list.

use std::cell::RefCell;
use std::collections::HashMap;

use super::ordered::changed_ids;
use super::per_row;
use super::Keeping;
use super::{diff, entry, extend, idle, rows, way, At, Forward, Look, Rule, Updated, When};
use crate::change::{Change, Entry, Held, Key, Step};
use crate::maintain::motion::{Inside, ListMotion, Motion};
use crate::maintain::tables::{path_key, Kept, Saved, Table};
use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::plan::ops::Operation;
use crate::stdlib::text::slice_range;
use crate::types::ty::{strip, NqlType};
use crate::types::value::Value;

/// The input's elements in place order, per row.
#[derive(Default)]
struct Positions {
    /// The row's path and the element's place: its id.
    order: Table<Key>,
    /// How many elements each row has.
    lengths: Table<usize>,
}

impl Positions {
    fn tables(&self) -> Vec<(&'static str, Saved<'_>)> {
        vec![
            ("order", Saved::Keys(&self.order)),
            ("lengths", Saved::Counts(&self.lengths)),
        ]
    }

    fn begin(&self) {
        self.order.begin();
        self.lengths.begin();
    }

    fn length(&self, at: At, when: When) -> usize {
        self.lengths.get(when, &path_key(at.row)).unwrap_or(0)
    }

    /// The key and id of the element at `position`.
    fn at(&self, at: At, position: usize, when: When) -> Option<(Key, Key)> {
        let length = self.length(at, when);
        self.order
            .nth_under(when, &path_key(at.row), position, length)
    }

    fn insert(&self, at: At, input: NodeId, look: &Look) {
        let prefix = path_key(at.row);
        let elements = look.ids(input, &way(at.row), When::After);
        self.lengths.insert(prefix.clone(), elements.len());
        for (id, place) in elements {
            self.order.insert(prefix.join(&place), id);
        }
    }

    /// Follows the input's elements `changed`.
    fn update(&self, at: At, input: NodeId, changed: &[Key], look: &Look) {
        let prefix = path_key(at.row);
        let row = way(at.row);
        let mut length = self.length(at, When::After);

        // Every old entry goes before a new one is kept: places are taken over.
        for id in changed {
            if let Some(place) = look.place(input, &row, id, When::Before) {
                self.order.remove(&prefix.join(&place));
                length -= 1;
            }
        }
        for id in changed {
            if let Some(place) = look.place(input, &row, id, When::After) {
                self.order.insert(prefix.join(&place), id.clone());
                length += 1;
            }
        }
        self.lengths.insert(prefix, length);
    }

    fn remove(&self, at: At) {
        self.order.remove_under(&path_key(at.row));
        self.lengths.remove(&path_key(at.row));
    }

    fn clear(&self) {
        self.order.clear();
        self.lengths.clear();
    }

    fn kept(&self) -> Kept {
        self.order.kept() + self.lengths.kept()
    }

    /// Drops the elements of the row `prefix` outside `window`.
    fn trim(&self, prefix: &Key, window: Trim) {
        let Some(mut length) = self.lengths.get(When::After, prefix) else {
            return;
        };
        let (kept, outside) = match window {
            Trim::All => return,
            Trim::First(kept) => (kept, kept),
            Trim::Last(kept) => (kept, 0),
        };
        while length > kept {
            let found = self.order.nth_under(When::After, prefix, outside, length);
            self.order.remove(&found.expect("a position").0);
            length -= 1;
        }
        match length {
            0 => self.lengths.remove(prefix),
            _ => self.lengths.insert(prefix.clone(), length),
        }
    }
}

/// Which of the input's elements a slice still needs after a step.
#[derive(Clone, Copy, PartialEq)]
enum Trim {
    All,
    /// The first this many: `xs[:n]` where no element goes.
    First(usize),
    /// The last this many: `xs[-n:]`.
    Last(usize),
}

/// The value of a bound that is written in the query.
pub(super) fn constant(plan: &Plan, node: NodeId) -> Option<i64> {
    match plan.kind(node) {
        NodeKind::Literal {
            value: Value::Int(n),
        } => Some(*n),
        NodeKind::Lift { producer, .. } => constant(plan, *producer),
        // As `-5`, a function of one written value.
        NodeKind::Function {
            signature,
            arguments,
        } if arguments.len() == 1 => {
            let value = Value::Int(constant(plan, arguments[0])?);
            match signature.signature().kernel.call(&[&value]) {
                Ok(Value::Int(n)) => Some(n),
                _ => None,
            }
        }
        _ => None,
    }
}

/// The keys of the first and last element of a window that has one.
type Window = Option<(Key, Key)>;

pub(super) struct Slice {
    depth: usize,
    /// The input, then the bounds there are.
    inputs: Vec<NodeId>,
    from: bool,
    to: bool,
    positions: Positions,
    /// The bounds written in the query.
    constants: (Option<i64>, Option<i64>),
    /// The window a slice can keep to, and whether it does.
    trim: Trim,
    /// Nothing is asked for after its step.
    idle: bool,
    /// The rows of this step, to trim after it.
    rows: RefCell<Vec<Key>>,
    /// The windows found in this step.
    windows: RefCell<HashMap<(Key, When), Window>>,
}

impl Slice {
    pub fn new(plan: &Plan, node: NodeId) -> Slice {
        let NodeKind::Apply {
            operation: Operation::Slice { from, to },
            arguments,
            depth,
        } = plan.kind(node)
        else {
            panic!("not a slice");
        };
        let mut bounds = arguments[1..].iter().map(|&bound| constant(plan, bound));
        let constants = (
            from.then(|| bounds.next().expect("a lower bound"))
                .flatten(),
            to.then(|| bounds.next().expect("an upper bound")).flatten(),
        );
        Slice {
            depth: *depth,
            inputs: arguments.clone(),
            from: *from,
            to: *to,
            positions: Positions::default(),
            constants,
            trim: Trim::All,
            idle: false,
            rows: RefCell::default(),
            windows: RefCell::default(),
        }
    }

    /// `[:n]`, or `[0:n]`.
    fn first_of(&self) -> Option<usize> {
        let from_start = !self.from || self.constants.0 == Some(0);
        let to = self.constants.1.filter(|_| from_start)?;
        usize::try_from(to).ok()
    }

    /// `[-n:]`.
    fn last_of(&self) -> Option<usize> {
        let from = self.constants.0.filter(|_| !self.to)?;
        usize::try_from(from.checked_neg()?).ok().filter(|&n| n > 0)
    }

    /// Where `id` is in the window's own entries: what is kept of the input
    /// need not hold the elements that left.
    fn kept_place(&self, at: At, id: &Key, look: &Look, when: When) -> Option<Key> {
        let (first, last) = self.window(at, look, when)?;
        let entries = self.positions.order.between(when, &first, &last);
        let (key, _) = entries.into_iter().find(|(_, other)| other == id)?;
        key.strip_prefix(&path_key(at.row))
    }

    fn window(&self, at: At, look: &Look, when: When) -> Window {
        let key = (path_key(at.row), when);
        if let Some(window) = self.windows.borrow().get(&key) {
            return window.clone();
        }
        let row = way(at.row);
        // A written bound is not looked up, so that its node need not be.
        let mut bounds = self.inputs[1..].iter();
        let mut bound = |written: Option<i64>| {
            let node = *bounds.next().expect("a bound");
            written.unwrap_or_else(|| {
                let value = look.get(node, &row, when).to_value();
                let Value::Int(bound) = value else {
                    panic!("a slice bound is {value:?}");
                };
                bound
            })
        };
        let from = self.from.then(|| bound(self.constants.0));
        let to = self.to.then(|| bound(self.constants.1));
        let (from, to) = slice_range(self.positions.length(at, when), from, to);
        let window = (from < to).then(|| {
            let key = |position| self.positions.at(at, position, when).expect("a position").0;
            (key(from), key(to - 1))
        });
        self.windows.borrow_mut().insert(key, window.clone());
        window
    }

    /// Drops what was found of the row's window after the step.
    fn forget(&self, at: At) {
        let key = (path_key(at.row), When::After);
        self.windows.borrow_mut().remove(&key);
    }

    /// The ids that are now between the two windows' ends.
    fn crossed(&self, before: Window, after: Window) -> Vec<Key> {
        let spans = match (before, after) {
            (Some(before), Some(after)) => {
                let span = |a: Key, b: Key| match a <= b {
                    true => (a, b),
                    false => (b, a),
                };
                let firsts = (before.0 != after.0).then(|| span(before.0, after.0));
                let lasts = (before.1 != after.1).then(|| span(before.1, after.1));
                firsts.into_iter().chain(lasts).collect()
            }
            (before, after) => Vec::from_iter(before.or(after)),
        };
        spans
            .iter()
            .flat_map(|(first, last)| self.positions.order.between(When::After, first, last))
            .map(|(_, id)| id)
            .collect()
    }
}

impl Rule for Slice {
    fn keeping(&self) -> Option<(&'static str, Keeping)> {
        match self.trim {
            _ if self.idle => None,
            Trim::First(n) | Trim::Last(n) => Some(("the slice", Keeping::AtMost(n))),
            Trim::All => Some(("every element's position", Keeping::Elements)),
        }
    }

    fn window(&self) -> Option<usize> {
        match self.trim {
            Trim::First(n) | Trim::Last(n) => Some(n),
            Trim::All => None,
        }
    }

    fn motion(&self, inputs: &[&Motion]) -> Option<Motion> {
        Some(per_row(inputs, self.depth, &|row| {
            let input = row[0].rows();
            let bounds_change = row[1..].iter().any(|bound| bound.changes());
            let changes = row.iter().any(|input| input.changes());
            let list = if bounds_change {
                ListMotion {
                    end: true,
                    anywhere: true,
                    go: true,
                    ..input
                }
            } else if self.first_of().is_some() {
                // New rows fill the window and push others out; where rows
                // go, others come in at its end.
                ListMotion {
                    end: input.end || input.go || input.moves,
                    anywhere: input.anywhere || input.moves,
                    go: input.go || input.anywhere || input.moves,
                    ..input
                }
            } else if self.last_of().is_some() {
                ListMotion {
                    anywhere: input.anywhere || input.go || input.moves,
                    go: input.comes() || input.go || input.moves,
                    ..input
                }
            } else {
                ListMotion {
                    end: input.end && !self.to,
                    anywhere: input.comes() || input.go || input.moves,
                    go: input.comes() || input.go || input.moves,
                    ..input
                }
            };
            Motion {
                replaced: row.iter().any(|input| input.replaced),
                fails: changes && row.iter().any(|input| input.fails),
                inside: Inside::List(list),
            }
        }))
    }

    fn needs(&self, inputs: &[&Motion], needed: bool) -> Vec<bool> {
        let stirs = inputs.iter().any(|input| input.stirs(self.depth));
        let mut needs = vec![needed || stirs; inputs.len()];
        if self.trim != Trim::All {
            needs[0] = false;
        }
        let from = self.from.then_some(self.constants.0);
        let to = self.to.then_some(self.constants.1);
        for (need, written) in needs[1..].iter_mut().zip(from.into_iter().chain(to)) {
            *need &= written.is_none();
        }
        needs
    }

    fn settle(&mut self, inputs: &[&Motion], needed: bool) {
        self.idle = idle(inputs, self.depth, needed);
        let disturbed = inputs.iter().any(|input| input.disturbs(self.depth));
        if needed || disturbed {
            return;
        }
        if let Some(n) = self.first_of() {
            self.trim = Trim::First(n);
        } else if let Some(n) = self.last_of() {
            self.trim = Trim::Last(n);
        }
    }

    fn end(&self) {
        let rows = std::mem::take(&mut *self.rows.borrow_mut());
        if self.idle {
            self.positions.clear();
            return;
        }
        for row in rows {
            self.positions.trim(&row, self.trim);
        }
    }

    fn kept(&self) -> Kept {
        self.positions.kept()
    }

    fn depth(&self) -> usize {
        self.depth
    }

    fn inputs(&self) -> &[NodeId] {
        &self.inputs
    }

    /// The bounds.
    fn chooses(&self) -> Vec<NodeId> {
        self.inputs[1..].to_vec()
    }

    fn rows_of(&self) -> &[usize] {
        &[0]
    }

    fn skips_absent(&self) -> bool {
        true
    }

    fn keeps(&self) -> bool {
        true
    }

    fn tables(&self) -> Vec<(&'static str, Saved<'_>)> {
        self.positions.tables()
    }

    fn begin(&self) {
        self.positions.begin();
        self.windows.borrow_mut().clear();
    }

    fn value(&self, at: At, look: &Look, when: When) -> Held {
        let row = way(at.row);
        let elements = self.ids(at, &[], look, when).into_iter();
        Held::List(rows(
            elements
                .map(|(id, place)| {
                    let element = extend(&row, &[Step::Id(id.clone())]);
                    let value = look.get(self.inputs[0], &element, when);
                    (id, place, value)
                })
                .collect(),
        ))
    }

    fn forward(&self, at: At, rest: &[Step], _look: &Look, _when: When) -> Option<Forward> {
        let element = matches!(rest.first(), Some(Step::Id(_)));
        element.then(|| Forward::Value(self.inputs[0], extend(&way(at.row), rest)))
    }

    fn absent(&self, _at: At, _rest: &[Step], _look: &Look, _when: When) -> Option<Value> {
        None
    }

    fn ids(&self, at: At, _rest: &[Step], look: &Look, when: When) -> Vec<(Key, Key)> {
        let Some((first, last)) = self.window(at, look, when) else {
            return Vec::new();
        };
        let prefix = path_key(at.row);
        let entries = self.positions.order.between(when, &first, &last);
        entries
            .into_iter()
            .map(|(key, id)| (id, key.strip_prefix(&prefix).expect("under the row")))
            .collect()
    }

    fn place(&self, at: At, _rest: &[Step], id: &Key, look: &Look, when: When) -> Option<Key> {
        if self.trim != Trim::All {
            return self.kept_place(at, id, look, when);
        }
        let (first, last) = self.window(at, look, when)?;
        let place = look.place(self.inputs[0], &way(at.row), id, when)?;
        let key = path_key(at.row).join(&place);
        (first..=last).contains(&key).then_some(place)
    }

    fn insert(&self, at: At, look: &Look) -> Held {
        self.positions.insert(at, self.inputs[0], look);
        self.rows.borrow_mut().push(path_key(at.row));
        self.forget(at);
        look.row(self, at, When::After)
    }

    fn update(&self, at: At, changes: &[Option<&Change>], look: &Look) -> Updated {
        let mut touched = changed_ids(&changes[..1]);
        let before = self.window(at, look, When::Before);
        self.positions.update(at, self.inputs[0], &touched, look);
        self.rows.borrow_mut().push(path_key(at.row));
        self.forget(at);
        let after = self.window(at, look, When::After);
        touched.extend(self.crossed(before, after));
        Updated::Touched(touched)
    }

    fn remove(&self, at: At, _look: &Look) {
        self.positions.remove(at);
        self.forget(at);
    }

    fn element_change(
        &self,
        _at: At,
        id: &Key,
        changes: &[Option<&Change>],
        _look: &Look,
    ) -> Option<Change> {
        match entry(changes[0], id) {
            Some(Entry::Update { change, .. }) => change.clone(),
            _ => None,
        }
    }
}

/// `xs[i]` and `first`: the element at a position, or null.
pub(super) struct Pick {
    depth: usize,
    /// The input, then the index where it is not the first.
    inputs: Vec<NodeId>,
    positions: Positions,
    element: NqlType,
    idle: bool,
}

impl Pick {
    pub fn new(plan: &Plan, node: NodeId) -> Pick {
        let NodeKind::Apply {
            arguments, depth, ..
        } = plan.kind(node)
        else {
            panic!("not an index");
        };
        Pick {
            depth: *depth,
            inputs: arguments.clone(),
            positions: Positions::default(),
            element: strip(plan.ty(node), *depth).clone(),
            idle: false,
        }
    }

    /// The id of the element picked.
    fn picked(&self, at: At, look: &Look, when: When) -> Option<Key> {
        let index = match self.inputs.get(1) {
            Some(&index) => match look.get(index, &way(at.row), when).to_value() {
                Value::Int(index) => i128::from(index),
                other => panic!("an index is {other:?}"),
            },
            None => 0,
        };
        let length = self.positions.length(at, when);
        let position = match index < 0 {
            true => index + length as i128,
            false => index,
        };
        let position = usize::try_from(position).ok()?;
        self.positions.at(at, position, when).map(|(_, id)| id)
    }
}

impl Rule for Pick {
    fn keeping(&self) -> Option<(&'static str, Keeping)> {
        (!self.idle).then_some(("every element's position", Keeping::Elements))
    }

    /// Another element can come to be at the position.
    fn motion(&self, inputs: &[&Motion]) -> Option<Motion> {
        Some(per_row(inputs, self.depth, &|row| {
            let changes = row.iter().any(|input| input.changes());
            Motion::shaped(&self.element, changes)
        }))
    }

    fn needs(&self, inputs: &[&Motion], needed: bool) -> Vec<bool> {
        let stirs = inputs.iter().any(|input| input.stirs(self.depth));
        vec![needed || stirs; inputs.len()]
    }

    fn settle(&mut self, inputs: &[&Motion], needed: bool) {
        self.idle = idle(inputs, self.depth, needed);
    }

    fn end(&self) {
        if self.idle {
            self.positions.clear();
        }
    }

    fn kept(&self) -> Kept {
        self.positions.kept()
    }

    fn depth(&self) -> usize {
        self.depth
    }

    fn inputs(&self) -> &[NodeId] {
        &self.inputs
    }

    /// The bounds.
    fn chooses(&self) -> Vec<NodeId> {
        self.inputs[1..].to_vec()
    }

    fn rows_of(&self) -> &[usize] {
        &[0]
    }

    fn skips_absent(&self) -> bool {
        true
    }

    fn keeps(&self) -> bool {
        true
    }

    fn tables(&self) -> Vec<(&'static str, Saved<'_>)> {
        self.positions.tables()
    }

    fn begin(&self) {
        self.positions.begin();
    }

    /// Only where no element is at the position: otherwise it is forwarded.
    fn value(&self, _at: At, _look: &Look, _when: When) -> Held {
        Held::Value(Value::Null)
    }

    fn forward(&self, at: At, rest: &[Step], look: &Look, when: When) -> Option<Forward> {
        let id = self.picked(at, look, when)?;
        let element = extend(&way(at.row), &[Step::Id(id)]);
        Some(Forward::Value(self.inputs[0], extend(&element, rest)))
    }

    fn insert(&self, at: At, look: &Look) -> Held {
        self.positions.insert(at, self.inputs[0], look);
        look.get(at.node, &way(at.row), When::After)
    }

    fn update(&self, at: At, changes: &[Option<&Change>], look: &Look) -> Updated {
        let before = self.picked(at, look, When::Before);
        let changed = changed_ids(&changes[..1]);
        self.positions.update(at, self.inputs[0], &changed, look);
        let after = self.picked(at, look, When::After);

        // The same element: its change. Another: the value, where it differs.
        Updated::Change(match (before, after) {
            (Some(before), Some(after)) if before == after => match entry(changes[0], &after) {
                Some(Entry::Update { change, .. }) => change.clone(),
                _ => None,
            },
            (None, None) => None,
            _ => {
                let row = way(at.row);
                let old = look.get(at.node, &row, When::Before);
                let new = look.get(at.node, &row, When::After);
                diff(&old, &new).map(|_| Change::Set(new))
            }
        })
    }

    fn remove(&self, at: At, _look: &Look) {
        self.positions.remove(at);
    }
}
