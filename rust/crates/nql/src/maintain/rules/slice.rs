//! A slice, and `xs[i]`: the elements at some positions of the input. Both
//! keep the input's ids by place, and find a position from the nearer end, so
//! that a window near an end costs the window and not the list.

use std::cell::RefCell;
use std::collections::HashMap;

use super::ordered::changed_ids;
use super::{diff, entry, extend, rows, way, At, Forward, Look, Rule, Updated, When};
use crate::change::{Change, Entry, Held, Key, Step};
use crate::maintain::tables::{path_key, Kept, Table};
use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::plan::ops::Operation;
use crate::stdlib::text::slice_range;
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
    fn tables(&self) -> Vec<(&'static str, Kept<'_>)> {
        vec![
            ("order", Kept::Keys(&self.order)),
            ("lengths", Kept::Counts(&self.lengths)),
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
        Slice {
            depth: *depth,
            inputs: arguments.clone(),
            from: *from,
            to: *to,
            positions: Positions::default(),
            windows: RefCell::default(),
        }
    }

    fn window(&self, at: At, look: &Look, when: When) -> Window {
        let key = (path_key(at.row), when);
        if let Some(window) = self.windows.borrow().get(&key) {
            return window.clone();
        }
        let row = way(at.row);
        let mut bounds = self.inputs[1..].iter().map(|&bound| {
            let value = look.get(bound, &row, when).to_value();
            let Value::Int(bound) = value else {
                panic!("a slice bound is {value:?}");
            };
            bound
        });
        let from = self.from.then(|| bounds.next().expect("a lower bound"));
        let to = self.to.then(|| bounds.next().expect("an upper bound"));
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
    fn depth(&self) -> usize {
        self.depth
    }

    fn inputs(&self) -> &[NodeId] {
        &self.inputs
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

    fn tables(&self) -> Vec<(&'static str, Kept<'_>)> {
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
        let (first, last) = self.window(at, look, when)?;
        let place = look.place(self.inputs[0], &way(at.row), id, when)?;
        let key = path_key(at.row).join(&place);
        (first..=last).contains(&key).then_some(place)
    }

    fn insert(&self, at: At, look: &Look) -> Held {
        self.positions.insert(at, self.inputs[0], look);
        self.forget(at);
        look.row(self, at, When::After)
    }

    fn update(&self, at: At, changes: &[Option<&Change>], look: &Look) -> Updated {
        let mut touched = changed_ids(&changes[..1]);
        let before = self.window(at, look, When::Before);
        self.positions.update(at, self.inputs[0], &touched, look);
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
    fn depth(&self) -> usize {
        self.depth
    }

    fn inputs(&self) -> &[NodeId] {
        &self.inputs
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

    fn tables(&self) -> Vec<(&'static str, Kept<'_>)> {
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
