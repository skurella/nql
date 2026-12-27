//! The walk down the axes of `K` that makes one node's change from its
//! inputs' changes, with reset (a list replaced as a whole) and the one place
//! that writes entries for lists whose ids a rule chooses.

use std::collections::{BTreeMap, BTreeSet};

use super::lookup::{absence, extend, way, Look};
use super::rules::{At, Rule, Updated};
use super::tables::{path_key, When};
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

/// Rows below a path that a change of an outer input touches, as a tree of
/// their ids; the key None says the row at the path itself.
#[derive(Default)]
pub(super) struct Touched(BTreeMap<Option<Key>, Touched>);

impl Touched {
    /// The tree of the paths `rows`; `here` says whether they end at rows of
    /// `K` already.
    fn of(here: bool, rows: Vec<Vec<Key>>) -> Touched {
        let mut tree = Touched::default();
        for row in rows {
            let mut at = &mut tree;
            for id in row {
                at = at.0.entry(Some(id)).or_default();
            }
            at.0.entry(None).or_default();
        }
        debug_assert!(!here || tree.0.keys().all(Option::is_none));
        tree
    }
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
        self.keep(path);
        self.look.get(self.node, &way(path), When::After)
    }

    /// Keeps what later changes need for the rows under `path`, all new.
    pub fn keep(&self, path: &mut Vec<Key>) {
        if !self.rule.keeps() {
            return;
        }
        let ids = way(path);
        let inputs = self.rule.inputs();
        if self.outer_depth() == Some(path.len()) {
            self.rule.outer_insert(self.at(path), self.look);
        }
        if path.len() < self.rule.depth() {
            if self
                .look
                .above_absence(self.node, self.rule, &ids, When::After)
                .is_some()
            {
                return;
            }
            for (id, _) in self.look.ids(inputs[0], &ids, When::After) {
                path.push(id);
                self.keep(path);
                path.pop();
            }
            return;
        }
        if self.rule.skips_absent()
            && self
                .look
                .combined_absence(inputs, &ids, When::After)
                .is_some()
        {
            return;
        }
        self.rule.keep(self.at(path), self.look);
    }

    /// Drops what is kept for the rows there were under `path`.
    fn remove(&self, path: &[Key]) {
        if !self.rule.keeps() {
            return;
        }
        // Above the rows, everything kept under the path goes. The rows there
        // were are not asked for: what gave them may keep less by now.
        if path.len() < self.rule.depth() && self.rule.keyed_by_row() {
            let prefix = path_key(path);
            for (_, table) in self.rule.tables() {
                table.forget(&prefix);
            }
            return;
        }
        let ids = way(path);
        let inputs = self.rule.inputs();
        if path.len() < self.rule.depth() {
            if self
                .look
                .above_absence(self.node, self.rule, &ids, When::Before)
                .is_none()
            {
                for (id, _) in self.look.ids(inputs[0], &ids, When::Before) {
                    let mut below = path.to_vec();
                    below.push(id);
                    self.remove(&below);
                }
            }
        } else if !(self.rule.skips_absent()
            && self
                .look
                .combined_absence(inputs, &ids, When::Before)
                .is_some())
        {
            self.rule.remove(self.at(path), self.look);
        }
        if self.outer_depth() == Some(path.len()) {
            self.rule.outer_remove(self.at(path));
        }
    }

    fn at<'p>(&self, path: &'p [Key]) -> At<'p> {
        At {
            node: self.node,
            row: path,
        }
    }

    fn outer_depth(&self) -> Option<usize> {
        self.rule.outer().map(|(depth, _)| depth)
    }

    /// Everything under `path` made again: what was there removed, what is
    /// there inserted.
    fn reset(&self, path: &mut Vec<Key>) -> Option<Change> {
        self.remove(path);
        let value = self.insert(path);
        // A null or an error that stays is no change.
        if let Some(now) = absence(&value) {
            // Asked without building what was there, which may not be had.
            let before = self.look.absent(self.node, &way(path), When::Before);
            if before == Some(now) {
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

    /// The node's change under `path`, from each input's change there and each
    /// outer input's, with the rows below that the outer ones touch.
    pub fn walk(
        &self,
        path: &mut Vec<Key>,
        changes: &[Option<&Change>],
        outer: &[Option<&Change>],
        touched: &Touched,
    ) -> Option<Change> {
        let quiet = changes.iter().chain(outer).all(Option::is_none);
        if !self.all && quiet && touched.0.is_empty() {
            return None;
        }
        let ids = way(path);
        let inputs = self.rule.inputs();
        let is_set = |change: &Option<&Change>| matches!(change, Some(Change::Set(_)));

        // At the outer inputs' row, the rows their changes touch.
        let found;
        let mut touched = touched;
        if self.outer_depth() == Some(path.len()) && outer.iter().any(Option::is_some) {
            if outer.iter().any(is_set) {
                return self.reset(path);
            }
            let rows = self.rule.outer_update(self.at(path), outer, self.look);
            found = Touched::of(path.len() == self.rule.depth(), rows);
            touched = &found;
        }

        // Above the rows of K, a list replaced as a whole resets.
        if path.len() < self.rule.depth() {
            let above_outer = self.outer_depth().is_some_and(|depth| path.len() < depth);
            let replaced = changes.iter().any(is_set) || above_outer && outer.iter().any(is_set);
            let absent = [When::Before, When::After].into_iter().any(|when| {
                self.look
                    .above_absence(self.node, self.rule, &ids, when)
                    .is_some()
            });
            if replaced || absent {
                return self.reset(path);
            }
            return self.entries(path, changes, outer, touched);
        }

        // Nothing at this row after all.
        if !self.all && changes.iter().all(Option::is_none) && !touched.0.contains_key(&None) {
            return None;
        }

        // At a row, so does a list the rule works on.
        for &index in self.rule.rows_of() {
            if is_set(&changes[index]) || self.was_or_is_absent(&inputs[index..=index], &ids) {
                return self.reset(path);
            }
        }
        if self.rule.skips_absent() && self.was_or_is_absent(inputs, &ids) {
            return self.reset(path);
        }
        let changes: Vec<Option<&Change>> = changes.iter().chain(outer).copied().collect();
        match self.rule.update(self.at(path), &changes, self.look) {
            Updated::Change(change) => change,
            Updated::Touched(found) => self.emit(path, &changes, found),
        }
    }

    /// The change of the rows of `K`'s list at `path`, id by id.
    fn entries<'c>(
        &self,
        path: &mut Vec<Key>,
        changes: &[Option<&'c Change>],
        outer: &[Option<&'c Change>],
        touched: &Touched,
    ) -> Option<Change> {
        // The outer inputs pair with the others above their rows.
        let paired = self.outer_depth().is_some_and(|depth| path.len() < depth);
        let mut ids: BTreeSet<Key> = touched.0.keys().flatten().cloned().collect();
        let listed = changes.iter().chain(outer.iter().filter(|_| paired));
        for change in listed {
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
        let none = Touched::default();
        for id in ids {
            let found: Vec<Option<&Entry>> =
                changes.iter().map(|change| entry(*change, &id)).collect();
            let outer_found: Vec<Option<&Entry>> = match paired {
                true => outer.iter().map(|change| entry(*change, &id)).collect(),
                false => Vec::new(),
            };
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
                let below = |found: &Option<&'c Entry>| match found {
                    Some(Entry::Update { change, .. }) => change.as_ref(),
                    _ => None,
                };
                let outer_below: Vec<Option<&Change>> = match paired {
                    true => outer_found.iter().map(below).collect(),
                    // Outer changes keep their place past their own rows.
                    false => outer.to_vec(),
                };
                let below: Vec<Option<&Change>> = found.iter().map(below).collect();
                let place = found.iter().find_map(|found| match found {
                    Some(Entry::Update { place, .. }) => place.clone(),
                    _ => None,
                });
                let next = touched.0.get(&Some(id.clone())).unwrap_or(&none);
                let change = self.walk(path, &below, &outer_below, next);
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
