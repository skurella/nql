//! A filter: the input's elements whose predicate is true. While a predicate
//! is an error the list is the first such, and the places of the errors are
//! kept.

use super::{entry, extend, rows, way, At, Forward, Look, Rule, Updated, When};
use crate::change::{Change, Entry, Held, Key, Step};
use crate::maintain::tables::{path_key, Kept, Table};
use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::types::ty::list_depth;
use crate::types::value::Value;

pub(super) struct Filter {
    depth: usize,
    /// The input, then the predicate.
    inputs: [NodeId; 2],
    /// The row's path and the element's place: the predicate's error there.
    errors: Table<Value>,
}

impl Filter {
    pub fn new(plan: &Plan, node: NodeId) -> Filter {
        let NodeKind::Filter { input, predicate } = plan.kind(node) else {
            panic!("not a filter");
        };
        Filter {
            depth: list_depth(plan.ty(*predicate)) - 1,
            inputs: [*input, *predicate],
            errors: Table::default(),
        }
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
        let first = self.errors.first_under(when, &path_key(at.row));
        first.map(|(_, error)| error)
    }

    /// Keeps the error of the element `id`, if its predicate is one.
    fn note(&self, at: At, id: &Key, look: &Look) {
        let row = way(at.row);
        let Some(place) = look.place(self.inputs[0], &row, id, When::After) else {
            return;
        };
        if let error @ Value::Error(_) = self.predicate(&row, id, look, When::After) {
            self.errors.insert(path_key(at.row).join(&place), error);
        }
    }
}

impl Rule for Filter {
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

    fn tables(&self) -> Vec<(&'static str, Kept<'_>)> {
        vec![("errors", Kept::Values(&self.errors))]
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
        if let Some(error) = predicate.values().find(|value| value.is_error()) {
            return error.clone();
        }
        let kept = input.iter().zip(predicate.values());
        let kept = kept.filter(|(_, keep)| matches!(keep, Held::Value(Value::Bool(true))));
        Held::List(rows(
            kept.map(|((id, place, value), _)| (id, place, value.clone()))
                .collect(),
        ))
    }

    fn value(&self, at: At, look: &Look, when: When) -> Held {
        if let Some(error) = self.first_error(at, when) {
            return Held::Value(error);
        }
        let row = way(at.row);
        let elements = look.ids(self.inputs[0], &row, when).into_iter();
        let kept = elements.filter_map(|(id, place)| {
            let kept = self.passes(&row, &id, look, when);
            let element = extend(&row, &[Step::Id(id.clone())]);
            kept.then(|| (id, place, look.get(self.inputs[0], &element, when)))
        });
        Held::List(rows(kept.collect()))
    }

    fn forward(&self, at: At, rest: &[Step], _look: &Look, _when: When) -> Option<Forward> {
        let element = matches!(rest.first(), Some(Step::Id(_)));
        element.then(|| Forward::Value(self.inputs[0], extend(&way(at.row), rest)))
    }

    fn absent(&self, at: At, _rest: &[Step], _look: &Look, when: When) -> Option<Value> {
        self.first_error(at, when)
    }

    fn place(&self, at: At, _rest: &[Step], id: &Key, look: &Look, when: When) -> Option<Key> {
        let row = way(at.row);
        let place = look.place(self.inputs[0], &row, id, when)?;
        self.passes(&row, id, look, when).then_some(place)
    }

    fn insert(&self, at: At, look: &Look) -> Held {
        self.keep(at, look);
        look.get(at.node, &way(at.row), When::After)
    }

    fn keep(&self, at: At, look: &Look) {
        let row = way(at.row);
        let input = look.get(self.inputs[0], &row, When::After);
        let predicate = look.get(self.inputs[1], &row, When::After);
        let (Held::List(input), Held::List(predicate)) = (&input, &predicate) else {
            panic!("a filter of {input:?}");
        };
        for ((_, place, _), keep) in input.iter().zip(predicate.values()) {
            if let Held::Value(error @ Value::Error(_)) = keep {
                self.errors
                    .insert(path_key(at.row).join(&place), error.clone());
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
                self.errors.remove(&path_key(at.row).join(&place));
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
        self.errors.remove_under(&path_key(at.row));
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
