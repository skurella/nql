//! `distinct` and `union`: each element once, its id the element and its
//! place the first occurrence's; while an element holds an error the list is
//! that error. `union_all`: the elements of both lists, by side and then as
//! they were.

use std::collections::BTreeSet;

use super::ordered::{changed_ids, Failures};
use super::Keeping;
use super::{
    entry, extend, idle, listed, navigate, rows, way, At, Forward, Look, Rule, Updated, When,
};
use crate::change::{diff, Change, Entry, Held, Key, Step};
use crate::exec::first_error;
use crate::maintain::motion::{erring, per_row, Inside, ListMotion, Motion};
use crate::maintain::tables::{path_key, Kept, Saved, Table};
use crate::maintain::why::Behind;
use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::types::ty::{strip, NqlType};
use crate::types::value::Value;

/// A key equal for two values of one type where `group` and `distinct` hold
/// them equal: a dynamic object's null keys count.
pub(super) fn identity(value: &Value) -> Key {
    Key::of_value(&with_entries(value))
}

/// `value` with each object written as its entries, so that a key keeps the
/// ones that are null. A dynamic value holds no struct, so none is mistaken
/// for one.
fn with_entries(value: &Value) -> Value {
    let all = |values: &[Value]| values.iter().map(with_entries).collect();
    match value {
        Value::Object(object) => {
            let mut entries: Vec<(&str, &Value)> = object.iter().collect();
            entries.sort_by_key(|(key, _)| *key);
            let entries = entries.into_iter().map(|(key, value)| {
                Value::List(vec![Value::Text(key.into()), with_entries(value)])
            });
            Value::Struct(vec![Value::List(entries.collect())])
        }
        Value::Struct(fields) => Value::Struct(all(fields)),
        Value::List(items) => Value::List(all(items)),
        other => other.clone(),
    }
}

/// The depth and the lists of an `Apply`.
fn operands(plan: &Plan, node: NodeId) -> (usize, Vec<NodeId>) {
    let NodeKind::Apply {
        arguments, depth, ..
    } = plan.kind(node)
    else {
        panic!("not an operation");
    };
    (*depth, arguments.clone())
}

/// The place or id `key` of the list `side`, as one component.
fn sided(side: usize, key: &Key) -> Key {
    Key::tuple(&[Key::index(side), key.clone()])
}

fn unsided(key: &Key) -> (usize, Key) {
    let mut parts = key.untuple().expect("a side and a key");
    let inner = parts.pop().expect("a key");
    let side = parts.pop().and_then(|side| side.as_index());
    (side.expect("a side"), inner)
}

pub(super) struct Distinct {
    depth: usize,
    /// One list, or the two of a union.
    inputs: Vec<NodeId>,
    element: NqlType,
    /// The row's path, the element and where an occurrence is: its id there.
    occurrences: Table<Key>,
    /// The row's path and the first occurrence's place: the element.
    order: Table<Key>,
    /// By where the occurrence is.
    errors: Failures,
    /// Each element is kept once, and its occurrences dropped after each step.
    compact: bool,
    /// The row's path and the element: the first place and the value there,
    /// where `compact`.
    firsts: Table<(Key, Held)>,
    /// A row's elements are not touched after its step.
    idle: bool,
}

impl Distinct {
    pub fn new(plan: &Plan, node: NodeId) -> Distinct {
        let (depth, inputs) = operands(plan, node);
        Distinct {
            depth,
            inputs,
            element: strip(plan.ty(node), depth + 1).clone(),
            occurrences: Table::default(),
            order: Table::default(),
            errors: Failures::default(),
            compact: false,
            firsts: Table::default(),
            idle: false,
        }
    }

    fn element_of(&self, at: At, side: usize, id: &Key, look: &Look, when: When) -> Value {
        let element = extend(&way(at.row), &[Step::Id(id.clone())]);
        look.get(self.inputs[side], &element, when).to_value()
    }

    /// Where the element first is; None where it is not there.
    fn first_place(&self, at: At, element: &Key, when: When) -> Option<Key> {
        let kept = self.first(at, element, when).map(|(place, ..)| place);
        let stored = self.firsts.get(when, &path_key(at.row).join(element));
        kept.into_iter().chain(stored.map(|(place, _)| place)).min()
    }

    /// Keeps the value of the element where its first occurrence is a new one.
    fn note_first(&self, at: At, element: &Key, look: &Look) {
        let Some((place, side, id)) = self.first(at, element, When::After) else {
            return;
        };
        let path = path_key(at.row).join(element);
        let stored = self.firsts.get(When::After, &path);
        if stored.is_none_or(|(first, _)| place < first) {
            let value = self.element_of(at, side, &id, look, When::After);
            let value = Held::new(value, &self.element);
            self.firsts.insert(path, (place, value));
        }
    }

    /// The first occurrence among those kept: where it is, its side and its id.
    fn first(&self, at: At, element: &Key, when: When) -> Option<(Key, usize, Key)> {
        let prefix = path_key(at.row).join(element);
        let (key, id) = self.occurrences.first_under(when, &prefix)?;
        let place = key.strip_prefix(&prefix).expect("under the element");
        let (side, _) = unsided(&place);
        Some((place, side, id))
    }

    fn element(&self, at: At, element: &Key, look: &Look, when: When) -> Held {
        if self.compact {
            let stored = self.firsts.get(when, &path_key(at.row).join(element));
            return stored.expect("a first occurrence").1;
        }
        let (_, side, id) = self.first(at, element, when).expect("an occurrence");
        Held::new(self.element_of(at, side, &id, look, when), &self.element)
    }

    /// Keeps the occurrence of `value`, the element `id` of the list `side`,
    /// at `place` there; gives its element.
    fn add(&self, at: At, side: usize, id: Key, place: &Key, value: &Value) -> Key {
        let place = sided(side, place);
        if let Some(message) = first_error(value) {
            self.errors.note(at, &place, Value::Error(message.clone()));
        }
        let element = identity(value);
        let key = path_key(at.row).join(&element).join(&place);
        self.occurrences.insert(key, id);
        element
    }
}

impl Rule for Distinct {
    fn keeping(&self) -> Option<(&'static str, Keeping)> {
        match self.compact {
            _ if self.idle => None,
            true => Some(("each value once", Keeping::Each(self.inputs[0]))),
            false => Some(("every occurrence of each value", Keeping::Elements)),
        }
    }

    fn motion(&self, inputs: &[&Motion]) -> Option<Motion> {
        Some(per_row(inputs, self.depth, &|row| {
            let lists: Vec<ListMotion> = row.iter().map(|input| input.rows()).collect();
            let changes = lists.iter().any(|list| list.element.changes());
            let goes = lists.iter().any(|list| list.go);
            let comes = lists.iter().any(ListMotion::comes);
            let moves = lists.iter().any(|list| list.moves);
            // What the first list gains is before all of the second.
            let (first, rest) = lists.split_first().expect("a list");
            let between = !rest.is_empty() && first.comes();
            let moved = moves || goes || changes || between || first.anywhere;
            let list = ListMotion {
                end: lists.iter().any(|list| list.end),
                anywhere: between || changes || lists.iter().any(|list| list.anywhere),
                go: goes || changes,
                moves: moved || lists.iter().any(|list| list.anywhere),
                element: Box::new(Motion::shaped(&self.element, comes && moved)),
            };
            let mut kept = erring(list, row);
            kept.replaced |= row.iter().any(|input| input.replaced);
            kept
        }))
    }

    fn needs(&self, inputs: &[&Motion], _needed: bool) -> Vec<bool> {
        vec![!self.compact; inputs.len()]
    }

    fn settle(&mut self, inputs: &[&Motion], needed: bool) {
        let disturbed = inputs.iter().any(|input| input.disturbs(self.depth));
        self.compact = !needed && !disturbed;
        self.idle = idle(inputs, self.depth, needed);
        self.errors.least = !disturbed;
    }

    fn end(&self) {
        if self.compact {
            self.occurrences.clear();
            self.order.clear();
            if self.idle {
                self.firsts.clear();
            }
        }
    }

    fn kept(&self) -> Kept {
        self.occurrences.kept() + self.order.kept() + self.firsts.kept() + self.errors.kept()
    }

    fn depth(&self) -> usize {
        self.depth
    }

    fn inputs(&self) -> &[NodeId] {
        &self.inputs
    }

    /// The elements themselves say which there are.
    fn chooses(&self) -> Vec<NodeId> {
        self.inputs.to_vec()
    }

    /// An element is its first occurrence.
    fn behind(&self, at: At, rest: &[Step], look: &Look) -> Vec<Behind> {
        let row = way(at.row);
        let Some((Step::Id(element), _)) = rest.split_first() else {
            let inputs = self.inputs.iter();
            return inputs
                .map(|&input| Behind::Value(input, row.clone()))
                .collect();
        };
        let mut occurrences = self.inputs.iter().flat_map(|&input| {
            let ids = look.ids(input, &row, When::After).into_iter();
            ids.map(move |(id, _)| (input, id))
        });
        let first = occurrences.find_map(|(input, id)| {
            let path = extend(&row, &[Step::Id(id)]);
            let value = look.get(input, &path, When::After).to_value();
            (identity(&value) == *element).then_some(Behind::Value(input, path))
        });
        first.into_iter().collect()
    }

    fn rows_of(&self) -> &[usize] {
        &[0, 1][..self.inputs.len()]
    }

    fn skips_absent(&self) -> bool {
        true
    }

    fn keeps(&self) -> bool {
        true
    }

    fn tables(&self) -> Vec<(&'static str, Saved<'_>)> {
        vec![
            ("occurrences", Saved::Keys(&self.occurrences)),
            ("order", Saved::Keys(&self.order)),
            ("errors", self.errors.saved()),
            ("firsts", Saved::Helds(&self.firsts)),
        ]
    }

    fn begin(&self) {
        self.firsts.begin();
        self.occurrences.begin();
        self.order.begin();
        self.errors.begin();
    }

    fn value(&self, at: At, look: &Look, when: When) -> Held {
        if let Some(error) = self.errors.first(at, when) {
            return Held::Value(error);
        }
        let elements = self.ids(at, &[], look, when).into_iter();
        Held::List(rows(
            elements
                .map(|(element, place)| {
                    let value = self.element(at, &element, look, when);
                    (element, place, value)
                })
                .collect(),
        ))
    }

    fn absent(&self, at: At, rest: &[Step], look: &Look, when: When) -> Option<Value> {
        match rest {
            [] => self.errors.first(at, when),
            _ => super::absence(&self.part(at, rest, look, when)),
        }
    }

    fn part(&self, at: At, rest: &[Step], look: &Look, when: When) -> Held {
        match rest.split_first() {
            Some((Step::Id(element), inside)) => {
                navigate(&self.element(at, element, look, when), inside).clone()
            }
            _ => look.row(self, at, when),
        }
    }

    fn ids(&self, at: At, rest: &[Step], look: &Look, when: When) -> Vec<(Key, Key)> {
        if !rest.is_empty() {
            return listed(&self.part(at, rest, look, when));
        }
        let prefix = path_key(at.row);
        let entries = self.order.under(when, &prefix).into_iter();
        entries
            .map(|(key, element)| (element, key.strip_prefix(&prefix).expect("under the row")))
            .collect()
    }

    fn place(&self, at: At, rest: &[Step], id: &Key, look: &Look, when: When) -> Option<Key> {
        if rest.is_empty() {
            return self.first_place(at, id, when);
        }
        match self.part(at, rest, look, when) {
            Held::List(rows) => rows.place(id),
            _ => None,
        }
    }

    fn insert(&self, at: At, look: &Look) -> Held {
        let row = way(at.row);
        let prefix = path_key(at.row);
        let mut elements = BTreeSet::new();
        for (side, &input) in self.inputs.iter().enumerate() {
            for (id, place) in look.ids(input, &row, When::After) {
                let value = self.element_of(at, side, &id, look, When::After);
                elements.insert(self.add(at, side, id, &place, &value));
            }
        }
        for element in elements {
            if self.compact {
                self.note_first(at, &element, look);
            }
            let place = self.first_place(at, &element, When::After);
            let place = place.expect("an occurrence");
            self.order.insert(prefix.join(&place), element);
        }
        look.row(self, at, When::After)
    }

    fn update(&self, at: At, changes: &[Option<&Change>], look: &Look) -> Updated {
        let before = self.errors.first(at, When::Before);
        let row = way(at.row);
        let prefix = path_key(at.row);
        let changed: Vec<Vec<Key>> = changes
            .iter()
            .map(|&change| changed_ids(&[change]))
            .collect();
        let mut touched = BTreeSet::new();

        // Every old entry goes before a new one is kept: places are taken over.
        for (side, ids) in changed.iter().enumerate() {
            for id in ids {
                let Some(place) = look.place(self.inputs[side], &row, id, When::Before) else {
                    continue;
                };
                let element = identity(&self.element_of(at, side, id, look, When::Before));
                let place = sided(side, &place);
                self.occurrences.remove(&prefix.join(&element).join(&place));
                self.errors.forget(at, &place);
                touched.insert(element);
            }
        }
        for (side, ids) in changed.iter().enumerate() {
            for id in ids {
                let Some(place) = look.place(self.inputs[side], &row, id, When::After) else {
                    continue;
                };
                let value = self.element_of(at, side, id, look, When::After);
                touched.insert(self.add(at, side, id.clone(), &place, &value));
            }
        }

        // The values of elements with a new first occurrence.
        if self.compact {
            for element in &touched {
                self.note_first(at, element, look);
            }
        }

        // An element whose first occurrence is another moves, comes or goes.
        let moved: Vec<(&Key, Option<Key>, Option<Key>)> = touched
            .iter()
            .filter_map(|element| {
                let place = |when| self.first_place(at, element, when);
                let (was, is) = (place(When::Before), place(When::After));
                (was != is).then_some((element, was, is))
            })
            .collect();
        for (_, was, _) in &moved {
            if let Some(was) = was {
                self.order.remove(&prefix.join(was));
            }
        }
        for (element, _, is) in &moved {
            if let Some(is) = is {
                self.order.insert(prefix.join(is), (*element).clone());
            }
        }

        let touched = touched.into_iter().collect();
        self.errors.updated(self, at, look, before, touched)
    }

    fn remove(&self, at: At, _look: &Look) {
        self.occurrences.remove_under(&path_key(at.row));
        self.order.remove_under(&path_key(at.row));
        self.firsts.remove_under(&path_key(at.row));
        self.errors.remove(at);
    }

    /// An element is its id: only how the first occurrence writes it differs.
    fn element_change(
        &self,
        at: At,
        id: &Key,
        _changes: &[Option<&Change>],
        look: &Look,
    ) -> Option<Change> {
        let before = self.element(at, id, look, When::Before);
        diff(&before, &self.element(at, id, look, When::After))
    }
}

pub(super) struct UnionAll {
    depth: usize,
    inputs: Vec<NodeId>,
    /// The row's path and the element's place: its id on its side.
    order: Table<Key>,
    idle: bool,
}

impl UnionAll {
    pub fn new(plan: &Plan, node: NodeId) -> UnionAll {
        let (depth, inputs) = operands(plan, node);
        UnionAll {
            depth,
            inputs,
            order: Table::default(),
            idle: false,
        }
    }
}

impl Rule for UnionAll {
    fn keeping(&self) -> Option<(&'static str, Keeping)> {
        (!self.idle).then_some(("the order of both lists", Keeping::Elements))
    }

    /// The second list's elements are after all of the first's.
    fn motion(&self, inputs: &[&Motion]) -> Option<Motion> {
        Some(per_row(inputs, self.depth, &|row| {
            let (a, b) = (row[0].rows(), row[1].rows());
            let list = ListMotion {
                end: b.end && !a.comes(),
                anywhere: a.comes() || b.anywhere,
                go: a.go || b.go,
                moves: a.moves || b.moves,
                element: Box::new(a.element.or(&b.element)),
            };
            Motion {
                replaced: row.iter().any(|input| input.replaced),
                fails: row.iter().any(|input| input.fails),
                inside: Inside::List(list),
            }
        }))
    }

    fn needs(&self, inputs: &[&Motion], needed: bool) -> Vec<bool> {
        let disturbed = inputs.iter().any(|input| input.disturbs(self.depth));
        vec![needed || disturbed; inputs.len()]
    }

    fn settle(&mut self, inputs: &[&Motion], needed: bool) {
        let disturbed = inputs.iter().any(|input| input.disturbs(self.depth));
        self.idle = !needed && !disturbed;
    }

    fn end(&self) {
        if self.idle {
            self.order.clear();
        }
    }

    fn kept(&self) -> Kept {
        self.order.kept()
    }

    fn depth(&self) -> usize {
        self.depth
    }

    fn inputs(&self) -> &[NodeId] {
        &self.inputs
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
        vec![("order", Saved::Keys(&self.order))]
    }

    fn begin(&self) {
        self.order.begin();
    }

    fn value(&self, at: At, look: &Look, when: When) -> Held {
        let elements = self.ids(at, &[], look, when).into_iter();
        Held::List(rows(
            elements
                .map(|(id, place)| {
                    let element = extend(&way(at.row), &[Step::Id(id.clone())]);
                    let value = look.get(at.node, &element, when);
                    (id, place, value)
                })
                .collect(),
        ))
    }

    fn forward(&self, at: At, rest: &[Step], _look: &Look, _when: When) -> Option<Forward> {
        let Some((Step::Id(id), inside)) = rest.split_first() else {
            return None;
        };
        let (side, id) = unsided(id);
        let element = extend(&way(at.row), &[Step::Id(id)]);
        Some(Forward::Value(self.inputs[side], extend(&element, inside)))
    }

    fn absent(&self, _at: At, _rest: &[Step], _look: &Look, _when: When) -> Option<Value> {
        None
    }

    fn ids(&self, at: At, _rest: &[Step], _look: &Look, when: When) -> Vec<(Key, Key)> {
        let prefix = path_key(at.row);
        let entries = self.order.under(when, &prefix).into_iter();
        entries
            .map(|(key, id)| {
                let place = key.strip_prefix(&prefix).expect("under the row");
                let (side, _) = unsided(&place);
                (sided(side, &id), place)
            })
            .collect()
    }

    fn place(&self, at: At, _rest: &[Step], id: &Key, look: &Look, when: When) -> Option<Key> {
        let (side, id) = unsided(id);
        let place = look.place(self.inputs[side], &way(at.row), &id, when)?;
        Some(sided(side, &place))
    }

    fn insert(&self, at: At, look: &Look) -> Held {
        let prefix = path_key(at.row);
        for (side, &input) in self.inputs.iter().enumerate() {
            for (id, place) in look.ids(input, &way(at.row), When::After) {
                self.order.insert(prefix.join(&sided(side, &place)), id);
            }
        }
        look.row(self, at, When::After)
    }

    fn update(&self, at: At, changes: &[Option<&Change>], look: &Look) -> Updated {
        let row = way(at.row);
        let prefix = path_key(at.row);
        let changed: Vec<Vec<Key>> = changes
            .iter()
            .map(|&change| changed_ids(&[change]))
            .collect();

        // Every old entry goes before a new one is kept: places are taken over.
        for (side, ids) in changed.iter().enumerate() {
            for id in ids {
                if let Some(place) = look.place(self.inputs[side], &row, id, When::Before) {
                    self.order.remove(&prefix.join(&sided(side, &place)));
                }
            }
        }
        let mut touched = Vec::new();
        for (side, ids) in changed.iter().enumerate() {
            for id in ids {
                if let Some(place) = look.place(self.inputs[side], &row, id, When::After) {
                    let key = prefix.join(&sided(side, &place));
                    self.order.insert(key, id.clone());
                }
                touched.push(sided(side, id));
            }
        }
        Updated::Touched(touched)
    }

    fn remove(&self, at: At, _look: &Look) {
        self.order.remove_under(&path_key(at.row));
    }

    fn element_change(
        &self,
        _at: At,
        id: &Key,
        changes: &[Option<&Change>],
        _look: &Look,
    ) -> Option<Change> {
        let (side, id) = unsided(id);
        match entry(changes[side], &id) {
            Some(Entry::Update { change, .. }) => change.clone(),
            _ => None,
        }
    }
}
