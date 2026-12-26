//! A field of each struct of the producer: that field's part of its change.

use super::{extend, way, At, Forward, Look, Rule, Updated, When};
use crate::change::{Change, Held, Step};
use crate::maintain::motion::{per_row, Motion};
use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::types::ty::{list_depth, struct_element};

pub(super) struct Access {
    depth: usize,
    inputs: [NodeId; 1],
    field: u32,
}

impl Access {
    pub fn new(plan: &Plan, node: NodeId) -> Access {
        let NodeKind::FieldAccess {
            producer,
            field_name,
        } = plan.kind(node)
        else {
            panic!("not a field access");
        };
        let index = struct_element(plan.ty(*producer))
            .field_index(field_name)
            .expect("a field of the producer");
        Access {
            depth: list_depth(plan.ty(*producer)),
            inputs: [*producer],
            field: u32::try_from(index).expect("a field's place"),
        }
    }
}

impl Rule for Access {
    fn motion(&self, inputs: &[&Motion]) -> Option<Motion> {
        let field = self.field as usize;
        Some(per_row(inputs, self.depth, &|row| row[0].field(field)))
    }

    fn needs(&self, _inputs: &[&Motion], needed: bool) -> Vec<bool> {
        vec![needed]
    }

    fn depth(&self) -> usize {
        self.depth
    }

    fn inputs(&self) -> &[NodeId] {
        &self.inputs
    }

    fn value(&self, _at: At, _look: &Look, _when: When) -> Held {
        unreachable!("a field is always forwarded")
    }

    fn columnar(&self) -> bool {
        true
    }

    fn combine(&self, values: &[Held], _look: &Look, _when: When) -> Held {
        values[0].field(self.field as usize).clone()
    }

    fn forward(&self, at: At, rest: &[Step], _look: &Look, _when: When) -> Option<Forward> {
        let field = extend(&way(at.row), &[Step::Field(self.field)]);
        Some(Forward::Value(self.inputs[0], extend(&field, rest)))
    }

    fn update(&self, _at: At, changes: &[Option<&Change>], _look: &Look) -> Updated {
        Updated::Change(match changes[0] {
            Some(Change::Struct(fields)) => fields
                .iter()
                .find(|(index, _)| *index == self.field)
                .map(|(_, change)| change.clone()),
            // A null or an error struct is its own field.
            Some(Change::Set(value)) => Some(Change::Set(value.field(self.field as usize).clone())),
            Some(other) => panic!("a struct changed as {other:?}"),
            None => None,
        })
    }
}
