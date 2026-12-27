//! A filter that compares a value of each element with a value of its row of
//! `K`, as `orders[ts > add_seconds(now, -3600)]`: the elements are kept in
//! the order of the compared value, so that a bound that moves costs the
//! elements it passes, not all of them.

use super::{entry, extend, rows, way, At, Forward, Keeping, Look, Rule, Updated, When};
use crate::change::{Change, Entry, Held, Key, Step};
use crate::maintain::motion::{erring, per_row, ListMotion, Motion};
use crate::maintain::tables::{path_key, Kept, Saved, Table};
use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::types::domain::Domain;
use crate::types::ty::{element_of, list_depth};
use crate::types::value::Value;

/// How an element's value is to stand to the bound.
#[derive(Clone, Copy)]
enum Wanted {
    Less,
    AtMost,
    More,
    AtLeast,
}

pub(super) struct Range {
    depth: usize,
    /// The input, the compared value of each element, and the bound.
    inputs: [NodeId; 3],
    wanted: Wanted,
    /// The bound never changes, so no element is passed and none is ordered.
    fixed: bool,
    /// Row, then the value and the place: the element's id.
    order: Table<Key>,
    /// Row and place: the error the element's value is.
    errors: Table<Value>,
}

/// The value of the row of `K` that `node` lifts to the elements, where it
/// does.
fn lifted(plan: &Plan, node: NodeId, depth: usize) -> Option<NodeId> {
    match *plan.kind(node) {
        NodeKind::Lift {
            producer,
            zip_depth,
            depth: to,
            ..
        } => {
            let scalar = zip_depth == depth && list_depth(plan.ty(producer)) == depth;
            (scalar && to == depth + 1).then_some(producer)
        }
        _ => None,
    }
}

impl Range {
    /// The rule of a filter by one comparison with such a value; None for
    /// another node.
    pub fn new(plan: &Plan, node: NodeId) -> Option<Range> {
        let NodeKind::Filter { input, predicate } = *plan.kind(node) else {
            return None;
        };
        let NodeKind::Function {
            signature,
            arguments,
        } = plan.kind(predicate)
        else {
            return None;
        };
        let &[left, right] = arguments.as_slice() else {
            return None;
        };
        let depth = list_depth(plan.ty(predicate)).checked_sub(1)?;
        let (value, bound, wanted) = match (lifted(plan, left, depth), lifted(plan, right, depth)) {
            (None, Some(bound)) => (left, bound, wanted(&signature.function.name)?),
            // `bound < value` is `value > bound`.
            (Some(bound), None) => (right, bound, flipped(wanted(&signature.function.name)?)),
            _ => return None,
        };

        // Values of one type whose keys order as they compare.
        let domain = |node: NodeId| {
            let element = element_of(plan.ty(node));
            let primitive = element.kind.as_primitive().filter(|_| !element.optional)?;
            match primitive.domain() {
                Domain::Integer { .. } => Some(0),
                Domain::Date => Some(1),
                Domain::Timestamp { .. } => Some(2),
                Domain::Text { .. } => Some(3),
                _ => None,
            }
        };
        if domain(value).is_none() || domain(value) != domain(bound) {
            return None;
        }
        Some(Range {
            depth,
            inputs: [input, value, bound],
            wanted,
            fixed: false,
            order: Table::default(),
            errors: Table::default(),
        })
    }

    /// Whether an element of this value is kept at this bound; an error where
    /// either is.
    fn keeps_value(&self, value: &Value, bound: &Value) -> Result<bool, Value> {
        for side in [value, bound] {
            if let Value::Error(_) = side {
                return Err(side.clone());
            }
        }
        if *value == Value::Null || *bound == Value::Null {
            return Ok(false);
        }
        let ordering = Key::of_value(value).cmp(&Key::of_value(bound));
        Ok(match self.wanted {
            Wanted::Less => ordering.is_lt(),
            Wanted::AtMost => ordering.is_le(),
            Wanted::More => ordering.is_gt(),
            Wanted::AtLeast => ordering.is_ge(),
        })
    }

    fn value_of(&self, row: &[Step], id: &Key, look: &Look, when: When) -> Value {
        let element = extend(row, &[Step::Id(id.clone())]);
        look.get(self.inputs[1], &element, when).to_value()
    }

    fn bound(&self, at: At, look: &Look, when: When) -> Value {
        look.get(self.inputs[2], &way(at.row), when).to_value()
    }

    /// The error the list is: that of the first element whose value is one, or
    /// the bound's where there are elements.
    fn error(&self, at: At, look: &Look, when: When) -> Option<Value> {
        let own = self.errors.first_under(when, &path_key(at.row));
        if let Some((_, error)) = own {
            return Some(error);
        }
        match self.bound(at, look, when) {
            error @ Value::Error(_) => {
                let empty = look.ids(self.inputs[0], &way(at.row), when).is_empty();
                (!empty).then_some(error)
            }
            _ => None,
        }
    }

    fn indexed(&self, at: At, value: &Value, place: &Key) -> Key {
        let parts = [Key::of_value(value), place.clone()];
        path_key(at.row).join(&Key::tuple(&parts))
    }

    /// Keeps the element `id`, at `place`, or drops it.
    fn note(&self, at: At, id: &Key, place: &Key, value: Value, there: bool) {
        match (&value, there) {
            (Value::Error(_), true) => {
                self.errors
                    .insert(path_key(at.row).join(place), value.clone());
            }
            (Value::Error(_), false) => self.errors.remove(&path_key(at.row).join(place)),
            _ if self.fixed => {}
            (_, true) => self
                .order
                .insert(self.indexed(at, &value, place), id.clone()),
            (_, false) => self.order.remove(&self.indexed(at, &value, place)),
        }
    }

    /// The elements whose values are from one bound to another, ends and all:
    /// those a move between them may let in or out.
    fn passed(&self, at: At, one: &Value, other: &Value) -> Vec<Key> {
        let (one, other) = (Key::of_value(one), Key::of_value(other));
        let (low, high) = match one <= other {
            true => (one, other),
            false => (other, one),
        };
        let after = Key::of_value(&Value::Null);
        let first = path_key(at.row).join(&Key::tuple(&[low]));
        let last = path_key(at.row).join(&Key::tuple(&[high, after]));
        let found = self.order.between(When::After, &first, &last).into_iter();
        found.map(|(_, id)| id).collect()
    }
}

fn wanted(name: &str) -> Option<Wanted> {
    match name {
        "<" => Some(Wanted::Less),
        "<=" => Some(Wanted::AtMost),
        ">" => Some(Wanted::More),
        ">=" => Some(Wanted::AtLeast),
        _ => None,
    }
}

fn flipped(wanted: Wanted) -> Wanted {
    match wanted {
        Wanted::Less => Wanted::More,
        Wanted::AtMost => Wanted::AtLeast,
        Wanted::More => Wanted::Less,
        Wanted::AtLeast => Wanted::AtMost,
    }
}

impl Rule for Range {
    fn keeping(&self) -> Option<(&'static str, Keeping)> {
        // Where no bound moves, only errors are kept.
        (!self.fixed).then_some(("every element, by the value compared", Keeping::Elements))
    }

    /// As a filter; rows come and go as the bound moves too.
    fn motion(&self, inputs: &[&Motion]) -> Option<Motion> {
        Some(per_row(inputs, self.depth, &|row| {
            let input = row[0].rows();
            let flips = row[1].rows().element.changes() || row[2].changes();
            let list = ListMotion {
                anywhere: input.anywhere || flips,
                go: input.go || flips,
                ..input
            };
            let mut kept = erring(list, &row[..2]);
            kept.replaced |= row.iter().any(|input| input.replaced && !flips);
            kept
        }))
    }

    /// The elements are read where one can come back, or goes; the bound
    /// always, to say which of those that come are kept.
    fn needs(&self, inputs: &[&Motion], needed: bool) -> Vec<bool> {
        let moving =
            inputs.iter().any(|input| input.disturbs(self.depth)) || inputs[2].stirs(self.depth);
        vec![needed || moving, needed || moving, true]
    }

    fn settle(&mut self, inputs: &[&Motion], _needed: bool) {
        // The bound of a row that is there.
        self.fixed = !inputs[2].stirs(self.depth);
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
        self.inputs[1..].to_vec()
    }

    fn rows_of(&self) -> &[usize] {
        &[0, 1]
    }

    fn skips_absent(&self) -> bool {
        false
    }

    fn keeps(&self) -> bool {
        true
    }

    fn tables(&self) -> Vec<(&'static str, Saved<'_>)> {
        vec![
            ("order", Saved::Keys(&self.order)),
            ("errors", Saved::Values(&self.errors)),
        ]
    }

    fn begin(&self) {
        self.order.begin();
        self.errors.begin();
    }

    fn value(&self, at: At, look: &Look, when: When) -> Held {
        let row = way(at.row);
        if let Some(absent) = look.absent(self.inputs[0], &row, when) {
            return Held::Value(absent);
        }
        if let Some(error) = self.error(at, look, when) {
            return Held::Value(error);
        }
        let bound = self.bound(at, look, when);
        let elements = look.ids(self.inputs[0], &row, when).into_iter();
        let kept = elements.filter_map(|(id, place)| {
            let value = self.value_of(&row, &id, look, when);
            let kept = self.keeps_value(&value, &bound) == Ok(true);
            let element = extend(&row, &[Step::Id(id.clone())]);
            kept.then(|| (id, place, look.get(self.inputs[0], &element, when)))
        });
        Held::List(rows(kept.collect()))
    }

    fn forward(&self, at: At, rest: &[Step], _look: &Look, _when: When) -> Option<Forward> {
        let element = matches!(rest.first(), Some(Step::Id(_)));
        element.then(|| Forward::Value(self.inputs[0], extend(&way(at.row), rest)))
    }

    fn absent(&self, at: At, _rest: &[Step], look: &Look, when: When) -> Option<Value> {
        let absent = look.absent(self.inputs[0], &way(at.row), when);
        absent.or_else(|| self.error(at, look, when))
    }

    fn place(&self, at: At, _rest: &[Step], id: &Key, look: &Look, when: When) -> Option<Key> {
        let row = way(at.row);
        let place = look.place(self.inputs[0], &row, id, when)?;
        let value = self.value_of(&row, id, look, when);
        let kept = self.keeps_value(&value, &self.bound(at, look, when)) == Ok(true);
        kept.then_some(place)
    }

    fn insert(&self, at: At, look: &Look) -> Held {
        self.keep(at, look);
        look.get(at.node, &way(at.row), When::After)
    }

    fn keep(&self, at: At, look: &Look) {
        let row = way(at.row);
        if look.absent(self.inputs[0], &row, When::After).is_some() {
            return;
        }
        let input = look.get(self.inputs[0], &row, When::After);
        let values = look.get(self.inputs[1], &row, When::After);
        let (Held::List(input), Held::List(values)) = (&input, &values) else {
            panic!("a filter of {input:?}");
        };
        for ((id, place, _), value) in input.iter().zip(values.values()) {
            self.note(at, &id, &place, value.to_value(), true);
        }
    }

    fn update(&self, at: At, changes: &[Option<&Change>], look: &Look) -> Updated {
        let row = way(at.row);
        let mut touched: Vec<Key> = changes[..2]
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
        let before = self.error(at, look, When::Before);

        // Every old entry goes before a new one is kept: places are taken over.
        for when in [When::Before, When::After] {
            for id in &touched {
                if let Some(place) = look.place(self.inputs[0], &row, id, when) {
                    let value = self.value_of(&row, id, look, when);
                    self.note(at, id, &place, value, when == When::After);
                }
            }
        }

        // An error is told without building what was there.
        if let Some(error) = self.error(at, look, When::After) {
            let change = (before.as_ref() != Some(&error)).then(|| Change::Set(Held::Value(error)));
            return Updated::Change(change);
        }
        if before.is_some() {
            return Updated::compared(self, at, look);
        }
        if changes[2].is_some() {
            let old = self.bound(at, look, When::Before);
            let new = self.bound(at, look, When::After);
            // A bound that was an error over no elements keeps none.
            if matches!(old, Value::Error(_)) || matches!(new, Value::Error(_)) {
                return Updated::compared(self, at, look);
            }
            if old != new {
                touched.extend(self.passed(at, &old, &new));
            }
        }
        Updated::Touched(touched)
    }

    fn remove(&self, at: At, _look: &Look) {
        self.order.remove_under(&path_key(at.row));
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
