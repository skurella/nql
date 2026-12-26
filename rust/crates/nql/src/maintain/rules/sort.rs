//! A sort: the input's elements under their ids, each at the place its keys
//! and then the place it had make. While a key holds an error the list is
//! that error.

use super::ordered::{changed_ids, Failures};
use super::Keeping;
use super::{entry, extend, rows, way, At, Forward, Look, Rule, Updated, When};
use crate::change::{Change, Entry, Held, Key, Step};
use crate::exec::first_error;
use crate::maintain::motion::{erring, per_row, ListMotion, Motion};
use crate::maintain::tables::{path_key, Kept, Saved, Table};
use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::plan::ops::{Operation, SortKeys};
use crate::types::value::Value;

pub(super) struct Sort {
    depth: usize,
    /// The input, then the keys.
    inputs: [NodeId; 2],
    keys: SortKeys,
    /// The row's path and the element's new place: its id.
    order: Table<Key>,
    /// By the place the element had.
    errors: Failures,
    /// The order is not asked for after its step.
    idle: bool,
}

impl Sort {
    pub fn new(plan: &Plan, node: NodeId) -> Sort {
        let NodeKind::Apply {
            operation: Operation::Sort { keys },
            arguments,
            depth,
        } = plan.kind(node)
        else {
            panic!("not a sort");
        };
        Sort {
            depth: *depth,
            inputs: [arguments[0], arguments[1]],
            keys: keys.clone(),
            order: Table::default(),
            errors: Failures::default(),
            idle: false,
        }
    }

    /// The place of an element of these keys that the input has at `place`.
    fn sorted_place(&self, keys: &Value, place: &Key) -> Key {
        let mut parts: Vec<Key> = match (&self.keys, keys) {
            (SortKeys::Element(key), value) => {
                vec![Key::ordered(value, &key.order, key.descending)]
            }
            (SortKeys::Fields(keys), Value::Struct(fields)) => keys
                .iter()
                .zip(fields)
                .map(|(key, value)| Key::ordered(value, &key.order, key.descending))
                .collect(),
            (SortKeys::Fields(_), _) => Vec::new(),
        };
        parts.push(place.clone());
        Key::tuple(&parts)
    }

    fn keys_of(&self, row: &[Step], id: &Key, look: &Look, when: When) -> Value {
        let element = extend(row, &[Step::Id(id.clone())]);
        look.get(self.inputs[1], &element, when).to_value()
    }

    /// Keeps the element `id`, which the input has at `place` with `keys`.
    fn add(&self, at: At, id: Key, place: &Key, keys: &Value) {
        if let Some(message) = first_error(keys) {
            self.errors.note(at, place, Value::Error(message.clone()));
        }
        let sorted = self.sorted_place(keys, place);
        self.order.insert(path_key(at.row).join(&sorted), id);
    }
}

impl Rule for Sort {
    fn keeping(&self) -> Option<(&'static str, Keeping)> {
        (!self.idle).then_some(("every element's place in the order", Keeping::Elements))
    }

    /// An element comes wherever its keys put it.
    fn motion(&self, inputs: &[&Motion]) -> Option<Motion> {
        Some(per_row(inputs, self.depth, &|row| {
            let (input, keys) = (row[0].rows(), row[1].rows());
            let list = ListMotion {
                end: false,
                anywhere: input.comes(),
                moves: input.moves || keys.element.changes(),
                ..input
            };
            let mut sorted = erring(list, row);
            sorted.replaced |= row.iter().any(|input| input.replaced);
            sorted
        }))
    }

    fn needs(&self, inputs: &[&Motion], needed: bool) -> Vec<bool> {
        let disturbed = inputs.iter().any(|input| input.disturbs(self.depth));
        vec![needed || disturbed; 2]
    }

    fn settle(&mut self, inputs: &[&Motion], needed: bool) {
        let disturbed = inputs.iter().any(|input| input.disturbs(self.depth));
        self.idle = !needed && !disturbed;
        self.errors.least = !disturbed;
    }

    fn end(&self) {
        if self.idle {
            self.order.clear();
        }
    }

    fn kept(&self) -> Kept {
        self.order.kept() + self.errors.kept()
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
            ("order", Saved::Keys(&self.order)),
            ("errors", self.errors.saved()),
        ]
    }

    fn begin(&self) {
        self.order.begin();
        self.errors.begin();
    }

    fn value(&self, at: At, look: &Look, when: When) -> Held {
        if let Some(error) = self.errors.first(at, when) {
            return Held::Value(error);
        }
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

    fn absent(&self, at: At, _rest: &[Step], _look: &Look, when: When) -> Option<Value> {
        self.errors.first(at, when)
    }

    fn ids(&self, at: At, _rest: &[Step], _look: &Look, when: When) -> Vec<(Key, Key)> {
        let prefix = path_key(at.row);
        let entries = self.order.under(when, &prefix).into_iter();
        entries
            .map(|(key, id)| (id, key.strip_prefix(&prefix).expect("under the row")))
            .collect()
    }

    fn place(&self, at: At, _rest: &[Step], id: &Key, look: &Look, when: When) -> Option<Key> {
        let row = way(at.row);
        let place = look.place(self.inputs[0], &row, id, when)?;
        Some(self.sorted_place(&self.keys_of(&row, id, look, when), &place))
    }

    fn insert(&self, at: At, look: &Look) -> Held {
        let row = way(at.row);
        let Held::List(keys) = look.get(self.inputs[1], &row, When::After) else {
            panic!("the keys of a sort are a list");
        };
        for (id, place) in look.ids(self.inputs[0], &row, When::After) {
            let keys = keys.get(&id).expect("a key per element").to_value();
            self.add(at, id, &place, &keys);
        }
        look.row(self, at, When::After)
    }

    fn update(&self, at: At, changes: &[Option<&Change>], look: &Look) -> Updated {
        let touched = changed_ids(changes);
        let before = self.errors.first(at, When::Before);
        let row = way(at.row);

        // Every old entry goes before a new one is kept: places are taken over.
        for id in &touched {
            if let Some(place) = look.place(self.inputs[0], &row, id, When::Before) {
                let sorted = self.sorted_place(&self.keys_of(&row, id, look, When::Before), &place);
                self.order.remove(&path_key(at.row).join(&sorted));
                self.errors.forget(at, &place);
            }
        }
        for id in &touched {
            if let Some(place) = look.place(self.inputs[0], &row, id, When::After) {
                let keys = self.keys_of(&row, id, look, When::After);
                self.add(at, id.clone(), &place, &keys);
            }
        }
        self.errors.updated(self, at, look, before, touched)
    }

    fn remove(&self, at: At, _look: &Look) {
        self.order.remove_under(&path_key(at.row));
        self.errors.remove(at);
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
