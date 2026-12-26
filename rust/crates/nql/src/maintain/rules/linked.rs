//! A computed link: what its reader gives for each producer row's key. The
//! keys of the rows a step touches are read in one call, and what was read is
//! kept: the link's data does not change.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use super::{absence, way, At, Keeping, Look, Rule, Updated, When};
use crate::change::{Change, Entry, Held, Key, Step};
use crate::exec::Executor;
use crate::maintain::motion::{per_row, Motion};
use crate::maintain::tables::{Kept, Size};
use crate::package::{LinkDef, Request};
use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::types::cardinality::{Alignment, Minted};
use crate::types::ty::{list_depth, strip, struct_element, NqlType};
use crate::types::value::Value;

pub(super) struct Linked {
    depth: usize,
    inputs: [NodeId; 1],
    link: Arc<LinkDef>,
    request: Request,
    /// The type of a list of producer structs, to read for many at once.
    producers: NqlType,
    /// The places of the key's fields.
    places: Vec<usize>,
    element: NqlType,
    read: RefCell<BTreeMap<Key, Held>>,
}

impl Linked {
    pub fn new(plan: &Plan, node: NodeId) -> Linked {
        let NodeKind::Link {
            producer,
            link,
            request,
        } = plan.kind(node)
        else {
            panic!("not a link");
        };
        let depth = list_depth(plan.ty(*producer));
        let row = strip(plan.ty(*producer), depth).clone();
        let record = struct_element(&row);
        let places = link
            .on
            .iter()
            .map(|on| record.field_index(on).expect("a key field is stored"))
            .collect();
        let alignment = Alignment::minted(Minted::Rows);
        Linked {
            depth,
            inputs: [*producer],
            link: link.clone(),
            request: request.clone(),
            producers: NqlType::list(alignment, row, false),
            places,
            element: strip(plan.ty(node), depth).clone(),
            read: RefCell::default(),
        }
    }

    /// The key a producer struct is read by.
    fn key(&self, producer: &Held) -> Key {
        let Held::Struct(fields) = producer else {
            panic!("a link of {producer:?}");
        };
        let values: Vec<Value> = self
            .places
            .iter()
            .map(|&place| fields[place].to_value())
            .collect();
        Key::of(&values.iter().collect::<Vec<_>>())
    }

    /// Reads, in one call, those of `producers` whose keys were not read.
    fn read(&self, producers: Vec<Held>, look: &Look) {
        let mut wanted = HashSet::new();
        let (keys, structs): (Vec<Key>, Vec<Value>) = producers
            .iter()
            .filter(|producer| absence(producer).is_none())
            .filter_map(|producer| {
                let key = self.key(producer);
                let new = !self.read.borrow().contains_key(&key) && wanted.insert(key.clone());
                new.then(|| (key, producer.to_value()))
            })
            .unzip();
        if keys.is_empty() {
            return;
        }
        let producers = Value::List(structs);
        let executor = Executor::new(look.catalog);
        match executor.link(&self.producers, &producers, &self.link, &self.request) {
            Ok(Value::List(values)) => {
                let mut read = self.read.borrow_mut();
                for (key, value) in keys.into_iter().zip(values) {
                    read.insert(key, Held::new(value, &self.element));
                }
            }
            Ok(other) => panic!("links of many are {other:?}"),
            Err(error) => {
                look.failure.borrow_mut().get_or_insert(error);
            }
        }
    }
}

/// The structs `levels` lists into `value`.
fn structs(value: &Held, levels: usize, found: &mut Vec<Held>) {
    match value {
        Held::List(rows) if levels > 0 => {
            for value in rows.values() {
                structs(value, levels - 1, found);
            }
        }
        value => found.push(value.clone()),
    }
}

impl Linked {
    /// The producer structs a change of the producer's list at `path` makes
    /// new or different.
    fn touched(&self, path: &mut Vec<Step>, change: &Change, look: &Look, found: &mut Vec<Held>) {
        let levels = self.depth - path.len();
        match change {
            Change::List(list) if levels > 0 => {
                for (id, entry) in list.entries() {
                    path.push(Step::Id(id.clone()));
                    match entry {
                        Entry::Insert { value, .. } => structs(value, levels - 1, found),
                        Entry::Update {
                            change: Some(change),
                            ..
                        } => self.touched(path, change, look, found),
                        _ => {}
                    }
                    path.pop();
                }
            }
            Change::Set(value) => structs(value, levels, found),
            _ => found.push(look.get(self.inputs[0], path, When::After)),
        }
    }
}

impl Rule for Linked {
    fn keeping(&self) -> Option<(&'static str, Keeping)> {
        Some(("what the link read for each key", Keeping::Elements))
    }

    /// The link's data does not change: its value does where the producer
    /// does.
    fn motion(&self, inputs: &[&Motion]) -> Option<Motion> {
        Some(per_row(inputs, self.depth, &|row| {
            Motion::shaped(&self.element, row[0].changes())
        }))
    }

    fn needs(&self, inputs: &[&Motion], needed: bool) -> Vec<bool> {
        vec![needed || inputs[0].disturbs(self.depth)]
    }

    fn kept(&self) -> Kept {
        let read = self.read.borrow();
        let sizes = read.iter().map(|(key, value)| key.bytes() + value.bytes());
        Kept {
            entries: read.len(),
            bytes: sizes.sum(),
        }
    }

    fn depth(&self) -> usize {
        self.depth
    }

    fn inputs(&self) -> &[NodeId] {
        &self.inputs
    }

    fn skips_absent(&self) -> bool {
        true
    }

    fn columnar(&self) -> bool {
        true
    }

    fn prepare(&self, look: &Look, changes: Option<&[Option<&Change>]>) {
        let mut found = Vec::new();
        match changes {
            None => {
                let whole = look.get(self.inputs[0], &[], When::After);
                structs(&whole, self.depth, &mut found);
            }
            Some([Some(change)]) => self.touched(&mut Vec::new(), change, look, &mut found),
            Some(_) => {}
        }
        self.read(found, look);
    }

    fn combine(&self, values: &[Held], look: &Look, _when: When) -> Held {
        if let Some(value) = absence(&values[0]) {
            return Held::Value(value);
        }
        self.read(vec![values[0].clone()], look);
        let read = self.read.borrow();
        // A read that failed leaves nothing, and ends the step.
        read.get(&self.key(&values[0]))
            .cloned()
            .unwrap_or(Held::Value(Value::Null))
    }

    fn update(&self, at: At, _changes: &[Option<&Change>], look: &Look) -> Updated {
        let row = way(at.row);
        let before = look.get(self.inputs[0], &row, When::Before);
        let after = look.get(self.inputs[0], &row, When::After);
        match self.key(&before) == self.key(&after) {
            true => Updated::Change(None),
            false => Updated::compared(self, at, look),
        }
    }
}
