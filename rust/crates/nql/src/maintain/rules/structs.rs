//! A struct and a list literal, built per row of `K` from parts: the parts'
//! changes.

use super::{extend, way, At, Forward, Look, Rule, Updated, When};
use crate::change::{Change, Entry, Held, Key, ListChange, Rows, Step};
use crate::maintain::motion::{per_row, Inside, ListMotion, Motion};
use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::types::ty::{list_depth, strip, NqlType};
use crate::types::value::Value;

pub(super) struct Struct {
    depth: usize,
    fields: Vec<NodeId>,
}

impl Struct {
    pub fn new(plan: &Plan, node: NodeId) -> Struct {
        let NodeKind::Struct { fields } = plan.kind(node) else {
            panic!("not a struct");
        };
        Struct {
            depth: list_depth(plan.ty(node)),
            fields: fields.iter().map(|(_, field)| *field).collect(),
        }
    }
}

impl Rule for Struct {
    fn motion(&self, inputs: &[&Motion]) -> Option<Motion> {
        Some(per_row(inputs, self.depth, &|fields| Motion {
            replaced: false,
            fails: false,
            inside: Inside::Struct(fields.iter().map(|&field| field.clone()).collect()),
        }))
    }

    fn needs(&self, inputs: &[&Motion], needed: bool) -> Vec<bool> {
        vec![needed; inputs.len()]
    }

    fn depth(&self) -> usize {
        self.depth
    }

    fn inputs(&self) -> &[NodeId] {
        &self.fields
    }

    fn value(&self, at: At, look: &Look, when: When) -> Held {
        let row = way(at.row);
        let fields = self.fields.iter();
        Held::Struct(fields.map(|&field| look.get(field, &row, when)).collect())
    }

    fn forward(&self, at: At, rest: &[Step], _look: &Look, _when: When) -> Option<Forward> {
        match rest.split_first() {
            Some((Step::Field(index), rest)) => Some(Forward::Value(
                self.fields[*index as usize],
                extend(&way(at.row), rest),
            )),
            _ => None,
        }
    }

    /// A struct is neither a null nor an error.
    fn absent(&self, _at: At, _rest: &[Step], _look: &Look, _when: When) -> Option<Value> {
        None
    }

    fn update(&self, _at: At, changes: &[Option<&Change>], _look: &Look) -> Updated {
        let fields = changes.iter().zip(0..);
        Updated::Change(Change::fields(
            fields
                .filter_map(|(change, index)| Some((index, (*change)?.clone())))
                .collect(),
        ))
    }
}

pub(super) struct ListLiteral {
    depth: usize,
    element: NqlType,
    elements: Vec<NodeId>,
}

impl ListLiteral {
    pub fn new(plan: &Plan, node: NodeId) -> ListLiteral {
        let NodeKind::ListLiteral { elements, depth } = plan.kind(node) else {
            panic!("not a list literal");
        };
        ListLiteral {
            depth: *depth,
            element: strip(plan.ty(node), *depth + 1).clone(),
            elements: elements.clone(),
        }
    }
}

impl Rule for ListLiteral {
    fn motion(&self, inputs: &[&Motion]) -> Option<Motion> {
        let still = Motion::still(&self.element);
        Some(per_row(inputs, self.depth, &|elements| {
            let element = elements.iter().fold(still.clone(), |all, one| all.or(one));
            Motion::list(ListMotion {
                end: false,
                anywhere: false,
                go: false,
                moves: false,
                element: Box::new(element),
            })
        }))
    }

    fn needs(&self, inputs: &[&Motion], needed: bool) -> Vec<bool> {
        vec![needed; inputs.len()]
    }

    fn depth(&self) -> usize {
        self.depth
    }

    fn inputs(&self) -> &[NodeId] {
        &self.elements
    }

    fn value(&self, at: At, look: &Look, when: When) -> Held {
        let row = way(at.row);
        let elements = self.elements.iter();
        Held::List(Rows::from_items(
            elements
                .map(|&element| look.get(element, &row, when))
                .collect(),
        ))
    }

    fn forward(&self, at: At, rest: &[Step], _look: &Look, _when: When) -> Option<Forward> {
        match rest.split_first() {
            Some((Step::Id(id), rest)) => {
                let element = self.elements[id.as_index().expect("an index")];
                Some(Forward::Value(element, extend(&way(at.row), rest)))
            }
            _ => None,
        }
    }

    fn update(&self, _at: At, changes: &[Option<&Change>], _look: &Look) -> Updated {
        let elements = changes.iter().enumerate();
        Updated::Change(ListChange::build(
            elements
                .filter_map(|(index, change)| {
                    let entry = Entry::Update {
                        place: None,
                        change: Some((*change)?.clone()),
                    };
                    Some((Key::index(index), entry))
                })
                .collect(),
        ))
    }
}
