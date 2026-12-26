//! A lift: the producer's value at each row of the donor's axes past `K`. Its
//! entries are the donor's, cut at the lift's depth; a change of the producer
//! goes under every donor row that was there and still is.

use std::collections::BTreeSet;

use super::{entry, extend, rows, way, At, Forward, Look, Rule, Updated, When};
use crate::change::{Change, Entry, Held, Key, ListChange, Step};
use crate::plan::node::{NodeId, NodeKind, Plan};

pub(super) struct Lift {
    zip_depth: usize,
    /// The donor's axes past `K`.
    levels: usize,
    /// The producer, then the donor.
    inputs: [NodeId; 2],
}

impl Lift {
    pub fn new(plan: &Plan, node: NodeId) -> Lift {
        let NodeKind::Lift {
            producer,
            donor,
            zip_depth,
            depth,
        } = plan.kind(node)
        else {
            panic!("not a lift");
        };
        Lift {
            zip_depth: *zip_depth,
            levels: depth - zip_depth,
            inputs: [*producer, *donor],
        }
    }

    /// The change at `path`, `level` donor axes into a row.
    fn change(
        &self,
        node: NodeId,
        path: &mut Vec<Step>,
        level: usize,
        [producer, donor]: [Option<&Change>; 2],
        look: &Look,
    ) -> Option<Change> {
        if level == self.levels {
            return producer.cloned();
        }
        if matches!(donor, Some(Change::Set(_))) {
            return Some(Change::Set(look.get(node, path, When::After)));
        }
        if look.absent(self.inputs[1], path, When::After).is_some() {
            return None;
        }

        // The donor's entries, and every donor row where the producer changed.
        let mut ids: BTreeSet<Key> = BTreeSet::new();
        if let Some(Change::List(list)) = donor {
            ids.extend(list.entries().iter().map(|(id, _)| id.clone()));
        }
        if producer.is_some() {
            let rows = look.ids(self.inputs[1], path, When::After);
            ids.extend(rows.into_iter().map(|(id, _)| id));
        }

        let mut entries = Vec::new();
        for id in ids {
            path.push(Step::Id(id.clone()));
            let out = match entry(donor, &id) {
                Some(Entry::Insert { place, .. }) => Entry::Insert {
                    place: place.clone(),
                    value: look.get(node, path, When::After),
                },
                Some(Entry::Remove) => Entry::Remove,
                found => {
                    let (place, below) = match found {
                        Some(Entry::Update { place, change }) => (place.clone(), change.as_ref()),
                        _ => (None, None),
                    };
                    let change = self.change(node, path, level + 1, [producer, below], look);
                    Entry::Update { place, change }
                }
            };
            path.pop();
            entries.push((id, out));
        }
        ListChange::build(entries)
    }
}

/// `value` at each row `levels` axes into `donor`.
fn repeat(value: &Held, donor: &Held, levels: usize) -> Held {
    if levels == 0 {
        return value.clone();
    }
    match donor {
        Held::List(found) => Held::List(rows(
            found
                .iter()
                .map(|(id, place, donor)| (id, place, repeat(value, donor, levels - 1)))
                .collect(),
        )),
        absent => absent.clone(),
    }
}

impl Rule for Lift {
    fn depth(&self) -> usize {
        self.zip_depth
    }

    fn inputs(&self) -> &[NodeId] {
        &self.inputs
    }

    fn value(&self, _at: At, _look: &Look, _when: When) -> Held {
        unreachable!("a lift is always forwarded")
    }

    fn columnar(&self) -> bool {
        true
    }

    fn combine(&self, values: &[Held], _look: &Look, _when: When) -> Held {
        repeat(&values[0], &values[1], self.levels)
    }

    fn forward(&self, at: At, rest: &[Step], _look: &Look, _when: When) -> Option<Forward> {
        let row = way(at.row);
        Some(match rest.get(self.levels..) {
            Some(inside) => Forward::Value(self.inputs[0], extend(&row, inside)),
            None => Forward::Shape(self.inputs[1], extend(&row, rest)),
        })
    }

    fn update(&self, at: At, changes: &[Option<&Change>], look: &Look) -> Updated {
        let changes = [changes[0], changes[1]];
        Updated::Change(self.change(at.node, &mut way(at.row), 0, changes, look))
    }
}
