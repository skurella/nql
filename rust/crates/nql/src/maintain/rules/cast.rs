//! A cast without a conversion keeps the operand, but where a null it may hold
//! is not one the target may: then the value is an error, or null under `::?`.
//! A cast of a list with a conversion converts element by element.

use super::ordered::{changed_ids, Failures};
use super::Keeping;
use super::{diff, extend, rows, way, At, Forward, Look, Rule, Updated, When};
use crate::change::{Change, Held, Key, Step};
use crate::exec::cast_whole;
use crate::maintain::motion::{erring, per_row, Motion};
use crate::maintain::tables::{Kept, Saved};
use crate::plan::catalog::Conversion;
use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::types::element::Kind;
use crate::types::ty::{element_kind, same_kind, strip, NqlType};
use crate::types::value::Value;

pub(super) struct Cast {
    depth: usize,
    inputs: [NodeId; 1],
    target: NqlType,
    cast_if: bool,
    can_fail: bool,
}

impl Cast {
    pub fn new(plan: &Plan, node: NodeId) -> Cast {
        let NodeKind::Cast {
            operand,
            cast_if,
            depth,
            ..
        } = plan.kind(node)
        else {
            panic!("not a cast");
        };
        let target = strip(plan.ty(node), *depth).clone();
        Cast {
            depth: *depth,
            inputs: [*operand],
            can_fail: allows_more_nulls(strip(plan.ty(*operand), *depth), &target),
            target,
            cast_if: *cast_if,
        }
    }
}

/// Whether the cast `node`, without a conversion, gives its operand's values:
/// not where structs take a common type, which changes them.
pub(super) fn keeps_values(plan: &Plan, node: NodeId) -> bool {
    let NodeKind::Cast { operand, depth, .. } = plan.kind(node) else {
        return false;
    };
    let source = strip(plan.ty(*operand), *depth);
    let target = strip(plan.ty(node), *depth);
    same_kind(element_kind(source), element_kind(target))
}

/// Whether `source` may be a null, at the value or at a list level inside it,
/// where `target` may not.
fn allows_more_nulls(source: &NqlType, target: &NqlType) -> bool {
    if source.optional && !target.optional {
        return true;
    }
    match (&source.kind, &target.kind) {
        (Kind::List(source), Kind::List(target)) => allows_more_nulls(&source.item, &target.item),
        _ => false,
    }
}

impl Rule for Cast {
    fn motion(&self, inputs: &[&Motion]) -> Option<Motion> {
        if !self.can_fail {
            return Some(inputs[0].clone());
        }
        Some(per_row(inputs, self.depth, &|row| {
            let mut operand = row[0].clone();
            operand.replaced |= operand.changes();
            operand
        }))
    }

    fn needs(&self, inputs: &[&Motion], needed: bool) -> Vec<bool> {
        let compares = self.can_fail && inputs[0].stirs(self.depth);
        vec![needed || compares]
    }

    fn depth(&self) -> usize {
        self.depth
    }

    fn inputs(&self) -> &[NodeId] {
        &self.inputs
    }

    fn columnar(&self) -> bool {
        true
    }

    fn combine(&self, values: &[Held], _look: &Look, _when: When) -> Held {
        let operand = values[0].clone();
        if !self.can_fail {
            return operand;
        }
        let value = operand.to_value();
        let cast = cast_whole(&value, None, &self.target, self.cast_if);
        match cast == value {
            true => operand,
            false => Held::new(cast, &self.target),
        }
    }

    fn forward(&self, at: At, rest: &[Step], _look: &Look, _when: When) -> Option<Forward> {
        let operand = || Forward::Value(self.inputs[0], extend(&way(at.row), rest));
        (!self.can_fail).then(operand)
    }

    fn update(&self, at: At, changes: &[Option<&Change>], look: &Look) -> Updated {
        if !self.can_fail {
            return Updated::Change(changes[0].cloned());
        }
        let before = look.row(self, at, When::Before);
        Updated::Change(diff(&before, &look.row(self, at, When::After)))
    }
}

/// Which of two ranges a failure is in: an operand's error value decides the
/// list before an element that does not convert.
const HELD: usize = 0;
const FAILED: usize = 1;

/// A cast of a list of scalars with a conversion: the operand's ids and
/// places, each element converted. While an element fails, the list is that
/// error, or null under `::?`.
pub(super) struct ListCast {
    depth: usize,
    inputs: [NodeId; 1],
    conversion: Conversion,
    target: NqlType,
    element: NqlType,
    cast_if: bool,
    /// By the range and the element's place: what the list is.
    failures: Failures,
}

impl ListCast {
    /// The rule of a cast with a conversion of lists of scalars; None for
    /// another cast.
    pub fn new(plan: &Plan, node: NodeId) -> Option<ListCast> {
        let NodeKind::Cast {
            operand,
            conversion: Some(conversion),
            cast_if,
            depth,
        } = plan.kind(node)
        else {
            return None;
        };
        let target = strip(plan.ty(node), *depth).clone();
        let Kind::List(list) = &target.kind else {
            return None;
        };
        let element = (*list.item).clone();
        matches!(element.kind, Kind::Primitive(_)).then(|| ListCast {
            depth: *depth,
            inputs: [*operand],
            conversion: conversion.clone(),
            element,
            target,
            cast_if: *cast_if,
            failures: Failures::default(),
        })
    }

    /// The operand at a row, where it is a null or an error: cast as a whole.
    fn absent_row(&self, at: At, look: &Look, when: When) -> Option<Value> {
        let value = look.absent(self.inputs[0], &way(at.row), when)?;
        let conversion = Some(&self.conversion);
        Some(cast_whole(&value, conversion, &self.target, self.cast_if))
    }

    fn operand(&self, at: At, id: &Key, look: &Look, when: When) -> Value {
        let element = extend(&way(at.row), &[Step::Id(id.clone())]);
        look.get(self.inputs[0], &element, when).to_value()
    }

    fn converted(&self, value: &Value) -> Value {
        cast_whole(value, Some(&self.conversion), &self.element, false)
    }

    fn note(&self, at: At, place: &Key, value: &Value) {
        let (range, failure) = match (value, self.converted(value)) {
            (Value::Error(_), error) => (HELD, error),
            (_, Value::Error(_)) if self.cast_if => (FAILED, Value::Null),
            (_, error @ Value::Error(_)) => (FAILED, error),
            _ => return,
        };
        let place = Key::index(range).join(place);
        self.failures.note(at, &place, failure);
    }
}

impl Rule for ListCast {
    fn motion(&self, inputs: &[&Motion]) -> Option<Motion> {
        Some(per_row(inputs, self.depth, &|row| {
            let mut list = row[0].rows();
            list.element = Box::new(Motion::leaf(list.element.changes()));
            let mut cast = erring(list, row);
            cast.replaced |= row[0].replaced;
            cast
        }))
    }

    fn needs(&self, inputs: &[&Motion], needed: bool) -> Vec<bool> {
        vec![needed || inputs[0].disturbs(self.depth)]
    }

    fn settle(&mut self, inputs: &[&Motion], _needed: bool) {
        self.failures.least = !inputs[0].disturbs(self.depth);
    }

    fn keeping(&self) -> Option<(&'static str, Keeping)> {
        None
    }

    fn kept(&self) -> Kept {
        self.failures.kept()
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

    fn keeps(&self) -> bool {
        true
    }

    fn tables(&self) -> Vec<(&'static str, Saved<'_>)> {
        vec![("failures", self.failures.saved())]
    }

    fn begin(&self) {
        self.failures.begin();
    }

    fn value(&self, at: At, look: &Look, when: When) -> Held {
        if let Some(value) = self.absent_row(at, look, when) {
            return Held::Value(value);
        }
        if let Some(failure) = self.failures.first(at, when) {
            return Held::Value(failure);
        }
        let elements = look.ids(self.inputs[0], &way(at.row), when).into_iter();
        Held::List(rows(
            elements
                .map(|(id, place)| {
                    let value = self.converted(&self.operand(at, &id, look, when));
                    (id, place, Held::Value(value))
                })
                .collect(),
        ))
    }

    fn absent(&self, at: At, rest: &[Step], look: &Look, when: When) -> Option<Value> {
        match rest {
            [] => self
                .absent_row(at, look, when)
                .or_else(|| self.failures.first(at, when)),
            _ => super::absence(&self.part(at, rest, look, when)),
        }
    }

    fn part(&self, at: At, rest: &[Step], look: &Look, when: When) -> Held {
        match rest.split_first() {
            Some((Step::Id(id), _)) => {
                Held::Value(self.converted(&self.operand(at, id, look, when)))
            }
            _ => look.row(self, at, when),
        }
    }

    fn ids(&self, at: At, _rest: &[Step], look: &Look, when: When) -> Vec<(Key, Key)> {
        look.ids(self.inputs[0], &way(at.row), when)
    }

    fn place(&self, at: At, _rest: &[Step], id: &Key, look: &Look, when: When) -> Option<Key> {
        look.place(self.inputs[0], &way(at.row), id, when)
    }

    fn insert(&self, at: At, look: &Look) -> Held {
        if self.absent_row(at, look, When::After).is_none() {
            for (id, place) in look.ids(self.inputs[0], &way(at.row), When::After) {
                let value = self.operand(at, &id, look, When::After);
                self.note(at, &place, &value);
            }
        }
        look.row(self, at, When::After)
    }

    fn update(&self, at: At, changes: &[Option<&Change>], look: &Look) -> Updated {
        let touched = changed_ids(changes);
        let before = self.failures.first(at, When::Before);
        let row = way(at.row);

        // Every old entry goes before a new one is kept: places are taken over.
        for id in &touched {
            if let Some(place) = look.place(self.inputs[0], &row, id, When::Before) {
                for range in [HELD, FAILED] {
                    self.failures.forget(at, &Key::index(range).join(&place));
                }
            }
        }
        for id in &touched {
            if let Some(place) = look.place(self.inputs[0], &row, id, When::After) {
                let value = self.operand(at, id, look, When::After);
                self.note(at, &place, &value);
            }
        }
        self.failures.updated(self, at, look, before, touched)
    }

    fn remove(&self, at: At, _look: &Look) {
        self.failures.remove(at);
    }

    fn element_change(
        &self,
        at: At,
        id: &Key,
        _changes: &[Option<&Change>],
        look: &Look,
    ) -> Option<Change> {
        let before = Held::Value(self.converted(&self.operand(at, id, look, When::Before)));
        let after = self.converted(&self.operand(at, id, look, When::After));
        diff(&before, &Held::Value(after))
    }
}
