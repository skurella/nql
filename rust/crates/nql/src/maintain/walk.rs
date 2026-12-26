//! The walk down the axes of `K` that makes one node's change from its
//! inputs' changes, with reset (a list replaced as a whole) and the one place
//! that writes entries for lists whose ids a rule chooses.

use std::collections::BTreeSet;

use super::lookup::{absence, extend, rows, way, Look};
use super::rules::{At, Rule, Updated};
use super::tables::When;
use crate::change::{Change, Entry, Held, Key, ListChange, Step};
use crate::plan::node::NodeId;

/// The walk of one node.
pub(super) struct Walk<'w, 'a> {
    pub look: &'w Look<'a>,
    pub node: NodeId,
    pub rule: &'a dyn Rule,
    /// A source the rule reads changed: every row is touched.
    pub all: bool,
}

/// The entry of `id` in a change of a list.
pub(super) fn entry<'c>(change: Option<&'c Change>, id: &Key) -> Option<&'c Entry> {
    match change {
        Some(Change::List(list)) => {
            let entries = list.entries();
            let found = entries.binary_search_by(|(other, _)| other.cmp(id));
            found.ok().map(|index| &entries[index].1)
        }
        _ => None,
    }
}

impl Walk<'_, '_> {
    /// The node's value in the rows under `path`, all of them new; what later
    /// changes need is kept.
    pub fn insert(&self, path: &mut Vec<Key>) -> Held {
        let ids = way(path);
        let inputs = self.rule.inputs();
        if path.len() < self.rule.depth() {
            if let Some(value) = self.look.combined_absence(inputs, &ids, When::After) {
                return Held::Value(value);
            }
            let found = self.look.ids(inputs[0], &ids, When::After);
            let elements: Vec<(Key, Key, Held)> = found
                .into_iter()
                .map(|(id, place)| {
                    path.push(id.clone());
                    let value = self.insert(path);
                    path.pop();
                    (id, place, value)
                })
                .collect();
            return Held::List(rows(elements));
        }
        if self.rule.skips_absent() {
            if let Some(value) = self.look.combined_absence(inputs, &ids, When::After) {
                return Held::Value(value);
            }
        }
        let at = At {
            node: self.node,
            row: path,
        };
        self.rule.insert(at, self.look)
    }

    /// Drops what is kept for the rows there were under `path`.
    fn remove(&self, path: &mut Vec<Key>) {
        // Nothing is kept: the rows there were need not be asked for.
        if !self.rule.keeps() {
            return;
        }
        let ids = way(path);
        let inputs = self.rule.inputs();
        let absent = || self.look.combined_absence(inputs, &ids, When::Before);
        if path.len() < self.rule.depth() {
            if absent().is_some() {
                return;
            }
            for (id, _) in self.look.ids(inputs[0], &ids, When::Before) {
                path.push(id);
                self.remove(path);
                path.pop();
            }
            return;
        }
        if self.rule.skips_absent() && absent().is_some() {
            return;
        }
        let at = At {
            node: self.node,
            row: path,
        };
        self.rule.remove(at, self.look);
    }

    /// Everything under `path` made again: what was there removed, what is
    /// there inserted.
    fn reset(&self, path: &mut Vec<Key>) -> Option<Change> {
        self.remove(path);
        let value = self.insert(path);
        // A null or an error that stays is no change.
        if absence(&value).is_some() {
            let before = self.look.get(self.node, &way(path), When::Before);
            if before == value {
                return None;
            }
        }
        Some(Change::Set(value))
    }

    /// Whether one of `inputs` is a null or an error at `path`, before or
    /// after.
    fn was_or_is_absent(&self, inputs: &[NodeId], path: &[Step]) -> bool {
        [When::Before, When::After]
            .into_iter()
            .any(|when| self.look.combined_absence(inputs, path, when).is_some())
    }

    /// The node's change under `path`, from each input's change there.
    pub fn walk(&self, path: &mut Vec<Key>, changes: &[Option<&Change>]) -> Option<Change> {
        if !self.all && changes.iter().all(Option::is_none) {
            return None;
        }
        let ids = way(path);
        let inputs = self.rule.inputs();
        let is_set = |index: usize| matches!(changes[index], Some(Change::Set(_)));

        // Above the rows of K, a list replaced as a whole resets.
        if path.len() < self.rule.depth() {
            if (0..changes.len()).any(is_set) || self.was_or_is_absent(inputs, &ids) {
                return self.reset(path);
            }
            return self.entries(path, changes);
        }

        // At a row, so does a list the rule works on.
        for &index in self.rule.rows_of() {
            if is_set(index) || self.was_or_is_absent(&inputs[index..=index], &ids) {
                return self.reset(path);
            }
        }
        if self.rule.skips_absent() && self.was_or_is_absent(inputs, &ids) {
            return self.reset(path);
        }
        let at = At {
            node: self.node,
            row: path,
        };
        match self.rule.update(at, changes, self.look) {
            Updated::Change(change) => change,
            Updated::Touched(touched) => self.emit(path, changes, touched),
        }
    }

    /// The change of the rows of `K`'s list at `path`, id by id.
    fn entries(&self, path: &mut Vec<Key>, changes: &[Option<&Change>]) -> Option<Change> {
        let mut ids: BTreeSet<Key> = BTreeSet::new();
        for change in changes {
            if let Some(Change::List(list)) = change {
                ids.extend(list.entries().iter().map(|(id, _)| id.clone()));
            }
        }
        if self.all {
            let here = way(path);
            let rows = self.look.ids(self.rule.inputs()[0], &here, When::After);
            ids.extend(rows.into_iter().map(|(id, _)| id));
        }

        let mut entries = Vec::new();
        for id in ids {
            let found: Vec<Option<&Entry>> =
                changes.iter().map(|change| entry(*change, &id)).collect();
            let inserted = found.iter().find_map(|found| match found {
                Some(Entry::Insert { place, .. }) => Some(place),
                _ => None,
            });
            let removed = found
                .iter()
                .any(|found| matches!(found, Some(Entry::Remove)));

            // An insert or a removal in one input is one in all of them.
            if inserted.is_some() || removed {
                debug_assert!(
                    self.all
                        || found.iter().all(|found| match found {
                            Some(Entry::Insert { .. }) => inserted.is_some(),
                            Some(Entry::Remove) => removed,
                            _ => false,
                        }),
                    "the ids of paired inputs differ at {id}: {found:?}"
                );
            }
            path.push(id.clone());
            let out = if let Some(place) = inserted {
                Some(Entry::Insert {
                    place: place.clone(),
                    value: self.insert(path),
                })
            } else if removed {
                self.remove(path);
                Some(Entry::Remove)
            } else {
                let below: Vec<Option<&Change>> = found
                    .iter()
                    .map(|found| match found {
                        Some(Entry::Update { change, .. }) => change.as_ref(),
                        _ => None,
                    })
                    .collect();
                let place = found.iter().find_map(|found| match found {
                    Some(Entry::Update { place, .. }) => place.clone(),
                    _ => None,
                });
                let change = self.walk(path, &below);
                Some(Entry::Update { place, change })
            };
            path.pop();
            entries.extend(out.map(|out| (id, out)));
        }
        ListChange::build(entries)
    }

    /// The entries for the ids a rule touched, from whether each was there
    /// and is there now.
    fn emit(
        &self,
        path: &[Key],
        changes: &[Option<&Change>],
        mut touched: Vec<Key>,
    ) -> Option<Change> {
        touched.sort();
        touched.dedup();
        let here = way(path);
        let at = At {
            node: self.node,
            row: path,
        };
        let mut entries = Vec::new();
        for id in touched {
            let before = self.look.place(self.node, &here, &id, When::Before);
            let after = self.look.place(self.node, &here, &id, When::After);
            let entry = match (before, after) {
                (None, None) => continue,
                (Some(_), None) => Entry::Remove,
                (None, Some(place)) => {
                    let element = extend(&here, &[Step::Id(id.clone())]);
                    Entry::Insert {
                        place: Some(place),
                        value: self.look.get(self.node, &element, When::After),
                    }
                }
                (Some(before), Some(after)) => Entry::Update {
                    place: (before != after).then_some(after),
                    change: self.rule.element_change(at, &id, changes, self.look),
                },
            };
            entries.push((id, entry));
        }
        ListChange::build(entries)
    }
}
