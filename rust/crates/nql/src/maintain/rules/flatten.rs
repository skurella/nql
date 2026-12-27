//! A flatten: the elements of the input's inner lists as one list per row of
//! `K`. An element's id is the tuple of the ids it has at the axes, and its
//! place that of its places. While an inner list is an error, the value is the
//! first such, by place.

use super::{entry, extend, rows, way, At, Forward, Keeping, Look, Rule, Updated, When};
use crate::change::{diff, Change, Entry, Held, Key, Step};
use crate::maintain::motion::{erring, per_row, ListMotion, Motion};
use crate::maintain::tables::{path_key, Kept, Saved, Table};
use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::types::ty::list_depth;
use crate::types::value::Value;

pub(super) struct Flatten {
    depth: usize,
    /// The axes past `K` that become one.
    axes: usize,
    inputs: [NodeId; 1],
    /// The row's path and an inner list's places: the error it is.
    errors: Table<Value>,
}

impl Flatten {
    pub fn new(plan: &Plan, node: NodeId) -> Flatten {
        let NodeKind::Flatten { input } = plan.kind(node) else {
            panic!("not a flatten");
        };
        let depth = list_depth(plan.ty(node)) - 1;
        Flatten {
            depth,
            axes: list_depth(plan.ty(*input)) - depth,
            inputs: [*input],
            errors: Table::default(),
        }
    }

    fn first_error(&self, at: At, when: When) -> Option<Value> {
        let first = self.errors.first_under(when, &path_key(at.row));
        first.map(|(_, error)| error)
    }

    /// Adds the elements of `list`, at `level` axes in, whose ids and places
    /// so far are given.
    fn gather(
        &self,
        list: &Held,
        level: usize,
        ids: &mut Vec<Key>,
        places: &mut Vec<Key>,
        found: &mut Vec<(Key, Key, Held)>,
    ) {
        let Held::List(list) = list else { return };
        for (id, place, value) in list.iter() {
            ids.push(id);
            places.push(place);
            match level + 1 == self.axes {
                true => found.push((Key::tuple(ids), Key::tuple(places), value.clone())),
                false => self.gather(value, level + 1, ids, places, found),
            }
            ids.pop();
            places.pop();
        }
    }

    /// The errors of the inner lists in `list`, at `level` axes in and the
    /// places `places`.
    fn scan(&self, row: &[Key], list: &Held, level: usize, places: &mut Vec<Key>) {
        match list {
            Held::Value(error @ Value::Error(_)) => {
                let at = path_key(row).join(&path_key(places));
                self.errors.insert(at, error.clone());
            }
            Held::List(list) if level + 1 < self.axes => {
                for (_, place, value) in list.iter() {
                    places.push(place);
                    self.scan(row, value, level + 1, places);
                    places.pop();
                }
            }
            _ => {}
        }
    }

    /// The path in the input of what `ids` leads to from the row.
    fn inner(row: &[Key], ids: &[Key]) -> Vec<Step> {
        extend(&way(row), &way(ids))
    }

    /// The places of `ids`, from the row, where each is there.
    fn places(&self, row: &[Key], ids: &[Key], look: &Look, when: When) -> Option<Vec<Key>> {
        let mut places = Vec::new();
        for (level, id) in ids.iter().enumerate() {
            let list = Flatten::inner(row, &ids[..level]);
            if look.absent(self.inputs[0], &list, when).is_some() {
                return None;
            }
            places.push(look.place(self.inputs[0], &list, id, when)?);
        }
        Some(places)
    }

    /// The ids of the elements under `ids`, itself an element where it has
    /// every axis.
    fn elements(&self, row: &[Key], ids: &mut Vec<Key>, look: &Look, when: When) -> Vec<Key> {
        if ids.len() == self.axes {
            return vec![Key::tuple(ids)];
        }
        let path = Flatten::inner(row, ids);
        let list = look.get(self.inputs[0], &path, when);
        let mut found = Vec::new();
        if let Held::List(list) = &list {
            for (id, _, _) in list.iter() {
                ids.push(id);
                found.extend(self.elements(row, ids, look, when));
                ids.pop();
            }
        }
        found
    }

    /// Goes down a change of the list at `ids`, finding the elements that may
    /// differ and keeping the errors up to date.
    fn follow(
        &self,
        row: &[Key],
        ids: &mut Vec<Key>,
        change: &Change,
        look: &Look,
        touched: &mut Vec<Key>,
        pass: When,
    ) {
        let Change::List(list) = change else {
            panic!("a list changed as {change:?}");
        };
        for (id, entry) in list.entries() {
            ids.push(id.clone());
            let leaf = ids.len() == self.axes;
            match entry {
                // Below a sublist that only changes, what differs is in it.
                Entry::Update {
                    place: None,
                    change: Some(change @ Change::List(_)),
                } if !leaf => self.follow(row, ids, change, look, touched, pass),
                _ => {
                    let Some(places) = self.places(row, ids, look, pass) else {
                        ids.pop();
                        continue;
                    };
                    touched.extend(self.elements(row, ids, look, pass));
                    if !leaf {
                        match pass {
                            When::Before => self
                                .errors
                                .remove_under(&path_key(row).join(&path_key(&places))),
                            When::After => {
                                let path = Flatten::inner(row, ids);
                                let list = look.get(self.inputs[0], &path, pass);
                                let mut places = places;
                                self.scan(row, &list, ids.len(), &mut places);
                            }
                        }
                    }
                }
            }
            ids.pop();
        }
    }
}

impl Rule for Flatten {
    fn keeping(&self) -> Option<(&'static str, Keeping)> {
        None
    }

    /// The inner lists' elements as one list: an element comes between those
    /// there are where an inner list gains one.
    fn motion(&self, inputs: &[&Motion]) -> Option<Motion> {
        Some(per_row(inputs, self.depth, &|row| {
            let mut list = row[0].rows();
            let mut replaced = row[0].replaced;
            for _ in 1..self.axes {
                let element = *list.element;
                let inner = element.rows();
                replaced |= element.replaced;
                list = ListMotion {
                    end: false,
                    anywhere: list.anywhere || list.end || inner.anywhere || inner.end,
                    go: list.go || inner.go || element.replaced,
                    moves: list.moves || inner.moves,
                    element: inner.element,
                };
            }
            // A row that comes can bring an inner list that is an error.
            let mut flat = erring(list, row);
            flat.replaced |= replaced;
            flat
        }))
    }

    fn needs(&self, inputs: &[&Motion], needed: bool) -> Vec<bool> {
        vec![needed || inputs[0].disturbs(self.depth)]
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
        vec![("errors", Saved::Values(&self.errors))]
    }

    fn begin(&self) {
        self.errors.begin();
    }

    fn columnar(&self) -> bool {
        true
    }

    fn combine(&self, values: &[Held], _look: &Look, _when: When) -> Held {
        // The first error on the way, in place order, is the value.
        fn error(list: &Held, levels: usize) -> Option<&Held> {
            match list {
                Held::List(list) if levels > 1 => {
                    list.values().find_map(|item| error(item, levels - 1))
                }
                value => value.is_error().then_some(value),
            }
        }
        if let Some(found) = error(&values[0], self.axes) {
            return found.clone();
        }
        let mut found = Vec::new();
        self.gather(&values[0], 0, &mut Vec::new(), &mut Vec::new(), &mut found);
        Held::List(rows(found))
    }

    fn value(&self, at: At, look: &Look, when: When) -> Held {
        let input = look.get(self.inputs[0], &way(at.row), when);
        self.combine(&[input], look, when)
    }

    fn forward(&self, at: At, rest: &[Step], _look: &Look, _when: When) -> Option<Forward> {
        let Some((Step::Id(id), rest)) = rest.split_first() else {
            return None;
        };
        let element = Flatten::inner(at.row, &id.parts());
        Some(Forward::Value(self.inputs[0], extend(&element, rest)))
    }

    fn absent(&self, at: At, _rest: &[Step], _look: &Look, when: When) -> Option<Value> {
        self.first_error(at, when)
    }

    fn place(&self, at: At, _rest: &[Step], id: &Key, look: &Look, when: When) -> Option<Key> {
        let places = self.places(at.row, &id.parts(), look, when)?;
        Some(Key::tuple(&places))
    }

    fn insert(&self, at: At, look: &Look) -> Held {
        self.keep(at, look);
        look.get(at.node, &way(at.row), When::After)
    }

    fn keep(&self, at: At, look: &Look) {
        let input = look.get(self.inputs[0], &way(at.row), When::After);
        self.scan(at.row, &input, 0, &mut Vec::new());
    }

    fn remove(&self, at: At, _look: &Look) {
        self.errors.remove_under(&path_key(at.row));
    }

    fn update(&self, at: At, changes: &[Option<&Change>], look: &Look) -> Updated {
        let before = self.first_error(at, When::Before);
        let mut touched = Vec::new();
        if let Some(change) = changes[0] {
            // Every old error goes before a new one is kept: places are taken
            // over.
            for pass in [When::Before, When::After] {
                self.follow(at.row, &mut Vec::new(), change, look, &mut touched, pass);
            }
        }
        match (before, self.first_error(at, When::After)) {
            (before, Some(error)) => Updated::Change(
                (before.as_ref() != Some(&error)).then(|| Change::Set(Held::Value(error))),
            ),
            (Some(_), None) => Updated::Change(Some(Change::Set(look.row(self, at, When::After)))),
            (None, None) => Updated::Touched(touched),
        }
    }

    fn element_change(
        &self,
        at: At,
        id: &Key,
        changes: &[Option<&Change>],
        look: &Look,
    ) -> Option<Change> {
        let parts = id.parts();
        let mut change = changes[0];
        for (level, part) in parts.iter().enumerate() {
            match entry(change, part) {
                Some(Entry::Update { change: below, .. }) => match below {
                    Some(Change::Set(_)) if level + 1 < parts.len() => {
                        let element = extend(&way(at.row), &[Step::Id(id.clone())]);
                        let before = look.get(at.node, &element, When::Before);
                        return diff(&before, &look.get(at.node, &element, When::After));
                    }
                    below => change = below.as_ref(),
                },
                _ => return None,
            }
        }
        change.cloned()
    }
}
