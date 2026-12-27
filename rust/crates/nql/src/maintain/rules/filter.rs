//! A filter: the input's elements whose predicate is true. While a predicate
//! is an error the list is the first such, and the places of the errors are
//! kept. Where errors are by row, as for final rows, the element is the error
//! instead: a row may stop being one before it is final.

use super::ordered::Failures;
use super::Keeping;
use super::{entry, extend, rows, way, At, Forward, Look, Rule, Updated, When};
use crate::change::{Change, Entry, Held, Key, Step};
use crate::maintain::motion::{erring, per_row, ListMotion, Motion};
use crate::maintain::tables::{Kept, Saved};
use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::types::ty::list_depth;
use crate::types::value::Value;

pub(crate) struct Filter {
    depth: usize,
    /// The input, then the predicate.
    inputs: [NodeId; 2],
    /// The predicate's errors, by the element's place.
    errors: Failures,
    by_row: bool,
}

impl Filter {
    pub fn new(plan: &Plan, node: NodeId) -> Filter {
        let NodeKind::Filter { input, predicate } = plan.kind(node) else {
            panic!("not a filter");
        };
        Filter {
            depth: list_depth(plan.ty(*predicate)) - 1,
            inputs: [*input, *predicate],
            errors: Failures::default(),
            by_row: false,
        }
    }

    pub fn errors_by_row(mut self) -> Filter {
        self.by_row = true;
        self
    }

    /// The error that the element `id` is, where errors are by row.
    fn failed(&self, row: &[Step], id: &Key, look: &Look, when: When) -> Option<Value> {
        let found = self.by_row.then(|| self.predicate(row, id, look, when))?;
        matches!(found, Value::Error(_)).then_some(found)
    }

    /// The predicate of the input's element `id`, which is there.
    fn predicate(&self, row: &[Step], id: &Key, look: &Look, when: When) -> Value {
        let element = extend(row, &[Step::Id(id.clone())]);
        look.get(self.inputs[1], &element, when).to_value()
    }

    fn passes(&self, row: &[Step], id: &Key, look: &Look, when: When) -> bool {
        self.predicate(row, id, look, when) == Value::Bool(true)
    }

    fn first_error(&self, at: At, when: When) -> Option<Value> {
        self.errors.first(at, when)
    }

    /// Keeps the error of the element `id`, if its predicate is one.
    fn note(&self, at: At, id: &Key, look: &Look) {
        if self.by_row {
            return;
        }
        let row = way(at.row);
        let Some(place) = look.place(self.inputs[0], &row, id, When::After) else {
            return;
        };
        if let error @ Value::Error(_) = self.predicate(&row, id, look, When::After) {
            self.errors.note(at, &place, error);
        }
    }
}

impl Rule for Filter {
    fn motion(&self, inputs: &[&Motion]) -> Option<Motion> {
        Some(per_row(inputs, self.depth, &|row| {
            let (input, predicate) = (row[0].rows(), row[1].rows());
            let flips = predicate.element.changes();
            let list = ListMotion {
                anywhere: input.anywhere || flips,
                go: input.go || flips,
                ..input
            };
            let mut kept = erring(list, row);
            kept.replaced |= row.iter().any(|input| input.replaced);
            kept
        }))
    }

    fn needs(&self, inputs: &[&Motion], needed: bool) -> Vec<bool> {
        let disturbed = inputs.iter().any(|input| input.disturbs(self.depth));
        vec![needed || disturbed; 2]
    }

    fn settle(&mut self, inputs: &[&Motion], _needed: bool) {
        self.errors.least = !inputs.iter().any(|input| input.disturbs(self.depth));
    }

    fn keeping(&self) -> Option<(&'static str, Keeping)> {
        None
    }

    fn kept(&self) -> Kept {
        self.errors.kept()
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
        vec![("errors", self.errors.saved())]
    }

    fn begin(&self) {
        self.errors.begin();
    }

    fn columnar(&self) -> bool {
        true
    }

    /// The input's and the predicate's lists of a row, which pair.
    fn combine(&self, values: &[Held], _look: &Look, _when: When) -> Held {
        let (Held::List(input), Held::List(predicate)) = (&values[0], &values[1]) else {
            panic!("a filter of {values:?}");
        };
        let error = predicate.values().find(|value| value.is_error());
        if let Some(error) = error.filter(|_| !self.by_row) {
            return error.clone();
        }
        let kept = input.iter().zip(predicate.values());
        let kept = kept.filter_map(|((id, place, value), keep)| match keep {
            Held::Value(Value::Bool(true)) => Some((id, place, value.clone())),
            Held::Value(Value::Error(_)) => Some((id, place, keep.clone())),
            _ => None,
        });
        Held::List(rows(kept.collect()))
    }

    fn value(&self, at: At, look: &Look, when: When) -> Held {
        if let Some(error) = self.first_error(at, when) {
            return Held::Value(error);
        }
        let row = way(at.row);
        let elements = look.ids(self.inputs[0], &row, when).into_iter();
        let kept = elements.filter_map(|(id, place)| {
            if let Some(error) = self.failed(&row, &id, look, when) {
                return Some((id, place, Held::Value(error)));
            }
            let kept = self.passes(&row, &id, look, when);
            let element = extend(&row, &[Step::Id(id.clone())]);
            kept.then(|| (id, place, look.get(self.inputs[0], &element, when)))
        });
        Held::List(rows(kept.collect()))
    }

    fn forward(&self, at: At, rest: &[Step], look: &Look, when: When) -> Option<Forward> {
        let Some(Step::Id(id)) = rest.first() else {
            return None;
        };
        // An element that is an error is not the input's.
        if self.failed(&way(at.row), id, look, when).is_some() {
            return None;
        }
        Some(Forward::Value(self.inputs[0], extend(&way(at.row), rest)))
    }

    fn absent(&self, at: At, _rest: &[Step], _look: &Look, when: When) -> Option<Value> {
        self.first_error(at, when)
    }

    fn place(&self, at: At, _rest: &[Step], id: &Key, look: &Look, when: When) -> Option<Key> {
        let row = way(at.row);
        let place = look.place(self.inputs[0], &row, id, when)?;
        let there = self.passes(&row, id, look, when);
        let there = there || self.failed(&row, id, look, when).is_some();
        there.then_some(place)
    }

    fn insert(&self, at: At, look: &Look) -> Held {
        self.keep(at, look);
        look.get(at.node, &way(at.row), When::After)
    }

    fn keep(&self, at: At, look: &Look) {
        if self.by_row {
            return;
        }
        let row = way(at.row);
        let input = look.get(self.inputs[0], &row, When::After);
        let predicate = look.get(self.inputs[1], &row, When::After);
        let (Held::List(input), Held::List(predicate)) = (&input, &predicate) else {
            panic!("a filter of {input:?}");
        };
        for ((_, place, _), keep) in input.iter().zip(predicate.values()) {
            if let Held::Value(error @ Value::Error(_)) = keep {
                self.errors.note(at, &place, error.clone());
            }
        }
    }

    fn update(&self, at: At, changes: &[Option<&Change>], look: &Look) -> Updated {
        let mut touched: Vec<Key> = changes
            .iter()
            .filter_map(|change| match change {
                Some(Change::List(list)) => Some(list.entries()),
                _ => None,
            })
            .flatten()
            .map(|(id, _)| id.clone())
            .collect();
        touched.sort();
        touched.dedup();

        // Every old error goes before a new one is kept: places are taken over.
        let before = self.first_error(at, When::Before);
        let row = way(at.row);
        for id in &touched {
            if let Some(place) = look.place(self.inputs[0], &row, id, When::Before) {
                self.errors.forget(at, &place);
            }
        }
        for id in &touched {
            self.note(at, id, look);
        }

        match (before, self.first_error(at, When::After)) {
            (before, Some(error)) => Updated::Change(
                (before.as_ref() != Some(&error)).then(|| Change::Set(Held::Value(error))),
            ),
            (Some(_), None) => Updated::Change(Some(Change::Set(look.row(self, at, When::After)))),
            (None, None) => Updated::Touched(touched),
        }
    }

    fn remove(&self, at: At, _look: &Look) {
        self.errors.remove(at);
    }

    fn element_change(
        &self,
        at: At,
        id: &Key,
        changes: &[Option<&Change>],
        look: &Look,
    ) -> Option<Change> {
        let row = way(at.row);
        let was = self.failed(&row, id, look, When::Before);
        match self.failed(&row, id, look, When::After) {
            Some(is) => return (was.as_ref() != Some(&is)).then(|| Change::Set(Held::Value(is))),
            None if was.is_some() => {
                let element = extend(&row, &[Step::Id(id.clone())]);
                let value = look.get(self.inputs[0], &element, When::After);
                return Some(Change::Set(value));
            }
            None => {}
        }
        match entry(changes[0], id) {
            Some(Entry::Update { change, .. }) => change.clone(),
            _ => None,
        }
    }
}
