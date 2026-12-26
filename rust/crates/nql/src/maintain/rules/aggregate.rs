//! The aggregates that follow their elements: `count`, `sum`, `avg`, `any`
//! and `all` by an accumulator per row, `min` and `max` by the elements in
//! order.

use super::ordered::Failures;
use super::Keeping;
use super::{extend, idle, way, At, Look, Rule, Updated, When};
use crate::change::{Change, Entry, Held, Key, Step};
use crate::maintain::motion::{per_row, Motion};
use crate::maintain::tables::{path_key, Kept, Saved, Table};
use crate::maintain::why::Behind;
use crate::plan::functions::AggregateSignature;
use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::stdlib::accumulator::Accumulator;
use crate::types::order::Order;
use crate::types::ty::element_kind;
use crate::types::value::Value;

/// Whether an aggregate has a rule here.
pub(super) fn kept(signature: &AggregateSignature) -> bool {
    Accumulator::new(signature).is_some() || extreme_order(signature).is_some()
}

/// The order `min` or `max` picks by, and whether it is `max`.
fn extreme_order(signature: &AggregateSignature) -> Option<(Order, bool)> {
    let greatest = match signature.declared_by.name() {
        "min" => false,
        "max" => true,
        _ => return None,
    };
    let primitive = element_kind(&signature.element).as_primitive()?;
    Some((Order::of(primitive.domain())?, greatest))
}

pub(super) fn rule(plan: &Plan, node: NodeId) -> Box<dyn Rule> {
    let NodeKind::Aggregate { signature, operand } = plan.kind(node) else {
        panic!("not an aggregate");
    };
    let depth = plan.context_depth(node);
    let inputs = [*operand];
    match extreme_order(signature) {
        Some((order, greatest)) => Box::new(Extreme {
            node,
            depth,
            inputs,
            order,
            greatest,
            ordered: Table::default(),
            errors: Failures::default(),
            least: false,
            idle: false,
        }),
        None => Box::new(Accumulated {
            depth,
            inputs,
            empty: Accumulator::new(signature).expect("an aggregate with an accumulator"),
            counts: signature.declared_by.name() == "count",
            state: Table::default(),
            idle: false,
        }),
    }
}

/// The element `id` of the operand's list at a row.
fn element(input: NodeId, at: At, id: &Key, look: &Look, when: When) -> Value {
    let path = extend(&way(at.row), &[Step::Id(id.clone())]);
    look.get(input, &path, when).to_value()
}

/// What happened to the elements of the operand: each id with whether it was
/// there and is, where its value or its place may differ.
fn elements(change: Option<&Change>) -> impl Iterator<Item = (&Key, bool, bool)> {
    let entries = match change {
        Some(Change::List(list)) => list.entries(),
        _ => &[],
    };
    entries.iter().map(|(id, entry)| match entry {
        Entry::Insert { .. } => (id, false, true),
        Entry::Remove => (id, true, false),
        Entry::Update { .. } => (id, true, true),
    })
}

struct Accumulated {
    depth: usize,
    inputs: [NodeId; 1],
    empty: Accumulator,
    /// `count` counts elements, whatever they are, without reading them.
    counts: bool,
    /// By the row's path.
    state: Table<Accumulator>,
    /// Nothing is asked for after its step.
    idle: bool,
}

impl Rule for Accumulated {
    fn takes_columns(&self) -> bool {
        true
    }

    fn append(&self, row: &[Key], _places: &[Key], elements: &[Value]) {
        let key = path_key(row);
        let state = self.state.get(When::After, &key);
        let mut state = state.unwrap_or_else(|| self.empty.clone());
        match self.counts {
            true => elements.iter().for_each(|_| state.add(&Value::Null)),
            false => elements.iter().for_each(|element| state.add(element)),
        }
        self.state.insert(key, state);
    }

    fn keeping(&self) -> Option<(&'static str, Keeping)> {
        (!self.idle).then_some(("a running total", Keeping::One))
    }

    fn motion(&self, inputs: &[&Motion]) -> Option<Motion> {
        Some(per_row(inputs, self.depth, &|row| {
            Motion::leaf(row[0].changes())
        }))
    }

    /// The elements there were are read where one goes or changes; a count
    /// reads none.
    fn needs(&self, inputs: &[&Motion], _needed: bool) -> Vec<bool> {
        let operand = inputs[0];
        let counted = self.counts && self.depth == 0;
        let asked = match counted {
            true => operand.replaced,
            false => operand.disturbs(self.depth),
        };
        vec![asked]
    }

    fn settle(&mut self, inputs: &[&Motion], needed: bool) {
        self.idle = idle(inputs, self.depth, needed);
    }

    fn end(&self) {
        if self.idle {
            self.state.clear();
        }
    }

    fn kept(&self) -> Kept {
        self.state.kept()
    }

    fn depth(&self) -> usize {
        self.depth
    }

    fn inputs(&self) -> &[NodeId] {
        &self.inputs
    }

    fn rows_of(&self) -> &[usize] {
        &[0]
    }

    /// The elements of the list; a count's only by being there.
    fn behind(&self, at: At, _rest: &[Step], look: &Look) -> Vec<Behind> {
        let row = way(at.row);
        if !self.counts {
            return vec![Behind::Value(self.inputs[0], row)];
        }
        let ids = look.ids(self.inputs[0], &row, When::After).into_iter();
        ids.map(|(id, _)| Behind::There(self.inputs[0], extend(&row, &[Step::Id(id)])))
            .collect()
    }

    fn skips_absent(&self) -> bool {
        true
    }

    fn keeps(&self) -> bool {
        true
    }

    fn memoized(&self) -> bool {
        false
    }

    fn tables(&self) -> Vec<(&'static str, Saved<'_>)> {
        vec![("state", Saved::Accumulators(&self.state, &self.empty))]
    }

    fn begin(&self) {
        self.state.begin();
    }

    fn value(&self, at: At, _look: &Look, when: When) -> Held {
        let state = self.state.get(when, &path_key(at.row));
        Held::Value(state.expect("a row that was inserted").value())
    }

    fn insert(&self, at: At, look: &Look) -> Held {
        let mut state = self.empty.clone();
        let row = way(at.row);
        if self.counts {
            for _ in look.ids(self.inputs[0], &row, When::After) {
                state.add(&Value::Null);
            }
        } else {
            let Held::List(rows) = look.get(self.inputs[0], &row, When::After) else {
                panic!("an aggregate of a value that is not a list");
            };
            for value in rows.values() {
                state.add(&value.to_value());
            }
        }
        self.state.insert(path_key(at.row), state);
        self.value(at, look, When::After)
    }

    fn update(&self, at: At, changes: &[Option<&Change>], look: &Look) -> Updated {
        let key = path_key(at.row);
        let mut state = self.state.get(When::After, &key).expect("a row");
        for (id, was, is) in elements(changes[0]) {
            // A count only cares whether an element came or went.
            if self.counts {
                match (was, is) {
                    (true, false) => state.sub(&Value::Null),
                    (false, true) => state.add(&Value::Null),
                    _ => {}
                }
                continue;
            }
            if was {
                state.sub(&element(self.inputs[0], at, id, look, When::Before));
            }
            if is {
                state.add(&element(self.inputs[0], at, id, look, When::After));
            }
        }
        self.state.insert(key, state);
        Updated::compared(self, at, look)
    }

    fn remove(&self, at: At, _look: &Look) {
        self.state.remove(&path_key(at.row));
    }
}

struct Extreme {
    node: NodeId,
    depth: usize,
    inputs: [NodeId; 1],
    order: Order,
    greatest: bool,
    /// By the row's path, the element in the order (reversed for `max`, so
    /// that the one picked comes first) and its place, which breaks ties.
    ordered: Table<Value>,
    errors: Failures,
    /// No element goes, so only the one picked is kept.
    least: bool,
    idle: bool,
}

impl Extreme {
    fn key(&self, at: At, value: &Value, place: &Key) -> Key {
        let ordered = Key::ordered(value, &self.order, self.greatest);
        path_key(at.row).join(&ordered).join(place)
    }

    /// Keeps the element `id`, which is there.
    fn add(&self, at: At, place: &Key, value: Value) {
        match value {
            Value::Null => {}
            Value::Error(_) => self.errors.note(at, place, value),
            value => self.keep(at, self.key(at, &value, place), value),
        }
    }

    fn keep(&self, at: At, key: Key, value: Value) {
        if self.least {
            let row = path_key(at.row);
            if let Some((first, _)) = self.ordered.first_under(When::After, &row) {
                if first < key {
                    return;
                }
                self.ordered.remove(&first);
            }
        }
        self.ordered.insert(key, value);
    }

    /// Takes out the element `id` as it was.
    fn take(&self, at: At, id: &Key, look: &Look) {
        let row = way(at.row);
        let place = look
            .place(self.inputs[0], &row, id, When::Before)
            .expect("an element that was there");
        match element(self.inputs[0], at, id, look, When::Before) {
            Value::Null => {}
            Value::Error(_) => self.errors.forget(at, &place),
            value => self.ordered.remove(&self.key(at, &value, &place)),
        }
    }
}

impl Rule for Extreme {
    fn takes_columns(&self) -> bool {
        true
    }

    fn append(&self, row: &[Key], places: &[Key], elements: &[Value]) {
        let at = At {
            node: self.node,
            row,
        };
        for (place, element) in places.iter().zip(elements) {
            self.add(at, place, element.clone());
        }
    }

    fn keeping(&self) -> Option<(&'static str, Keeping)> {
        match self.least {
            _ if self.idle => None,
            true => Some(("one value", Keeping::One)),
            false => Some(("every value, in order", Keeping::Elements)),
        }
    }

    fn motion(&self, inputs: &[&Motion]) -> Option<Motion> {
        Some(per_row(inputs, self.depth, &|row| {
            Motion::leaf(row[0].changes())
        }))
    }

    fn needs(&self, inputs: &[&Motion], _needed: bool) -> Vec<bool> {
        vec![inputs[0].disturbs(self.depth)]
    }

    fn settle(&mut self, inputs: &[&Motion], needed: bool) {
        self.idle = idle(inputs, self.depth, needed);
        self.least = !inputs[0].disturbs(self.depth);
        self.errors.least = self.least;
    }

    fn end(&self) {
        if self.idle {
            self.ordered.clear();
            self.errors.clear();
        }
    }

    fn kept(&self) -> Kept {
        self.ordered.kept() + self.errors.kept()
    }

    fn depth(&self) -> usize {
        self.depth
    }

    fn inputs(&self) -> &[NodeId] {
        &self.inputs
    }

    fn rows_of(&self) -> &[usize] {
        &[0]
    }

    /// The other elements chose it.
    fn chooses(&self) -> Vec<NodeId> {
        self.inputs.to_vec()
    }

    /// The element that is the value: the first of them.
    fn behind(&self, at: At, _rest: &[Step], look: &Look) -> Vec<Behind> {
        let row = way(at.row);
        let value = self.value(at, look, When::After).to_value();
        let ids = look.ids(self.inputs[0], &row, When::After).into_iter();
        let mut elements = ids.map(|(id, _)| extend(&row, &[Step::Id(id)]));
        let picked = elements
            .find(|element| look.get(self.inputs[0], element, When::After).to_value() == value);
        picked
            .map(|element| Behind::Value(self.inputs[0], element))
            .into_iter()
            .collect()
    }

    fn skips_absent(&self) -> bool {
        true
    }

    fn keeps(&self) -> bool {
        true
    }

    fn memoized(&self) -> bool {
        false
    }

    fn tables(&self) -> Vec<(&'static str, Saved<'_>)> {
        vec![
            ("ordered", Saved::Values(&self.ordered)),
            ("errors", self.errors.saved()),
        ]
    }

    fn begin(&self) {
        self.ordered.begin();
        self.errors.begin();
    }

    fn value(&self, at: At, _look: &Look, when: When) -> Held {
        if let Some(error) = self.errors.first(at, when) {
            return Held::Value(error);
        }
        let first = self.ordered.first_under(when, &path_key(at.row));
        Held::Value(first.map_or(Value::Null, |(_, value)| value))
    }

    fn insert(&self, at: At, look: &Look) -> Held {
        let row = way(at.row);
        let Held::List(rows) = look.get(self.inputs[0], &row, When::After) else {
            panic!("an aggregate of a value that is not a list");
        };
        for (_, place, value) in rows.iter() {
            self.add(at, &place, value.to_value());
        }
        self.value(at, look, When::After)
    }

    fn update(&self, at: At, changes: &[Option<&Change>], look: &Look) -> Updated {
        // Every old entry goes before a new one is kept: places are taken over.
        for (id, was, _) in elements(changes[0]) {
            if was {
                self.take(at, id, look);
            }
        }
        for (id, _, is) in elements(changes[0]) {
            if is {
                let row = way(at.row);
                let place = look
                    .place(self.inputs[0], &row, id, When::After)
                    .expect("an element that is there");
                let value = element(self.inputs[0], at, id, look, When::After);
                self.add(at, &place, value);
            }
        }
        Updated::compared(self, at, look)
    }

    fn remove(&self, at: At, _look: &Look) {
        self.ordered.remove_under(&path_key(at.row));
        self.errors.remove(at);
    }
}
