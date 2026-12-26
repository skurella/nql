//! `asc` and `desc`, which change no value: the operand's change.

use super::{At, Forward, Look, Rule, Updated, When};
use crate::change::{Change, Held, Step};
use crate::maintain::motion::Motion;
use crate::plan::node::{NodeId, NodeKind, Plan};

pub(super) struct Direction {
    inputs: [NodeId; 1],
}

impl Direction {
    pub fn new(plan: &Plan, node: NodeId) -> Direction {
        let NodeKind::Apply {
            arguments, depth, ..
        } = plan.kind(node)
        else {
            panic!("not a direction");
        };
        assert_eq!(*depth, 0, "a direction is of a whole value");
        Direction {
            inputs: [arguments[0]],
        }
    }
}

impl Rule for Direction {
    fn motion(&self, inputs: &[&Motion]) -> Option<Motion> {
        Some(inputs[0].clone())
    }

    fn needs(&self, _inputs: &[&Motion], needed: bool) -> Vec<bool> {
        vec![needed]
    }

    fn depth(&self) -> usize {
        0
    }

    fn inputs(&self) -> &[NodeId] {
        &self.inputs
    }

    fn value(&self, _at: At, _look: &Look, _when: When) -> Held {
        unreachable!("a direction is always forwarded")
    }

    fn columnar(&self) -> bool {
        true
    }

    fn combine(&self, values: &[Held], _look: &Look, _when: When) -> Held {
        values[0].clone()
    }

    fn forward(&self, _at: At, rest: &[Step], _look: &Look, _when: When) -> Option<Forward> {
        Some(Forward::Value(self.inputs[0], rest.to_vec()))
    }

    fn update(&self, _at: At, changes: &[Option<&Change>], _look: &Look) -> Updated {
        Updated::Change(changes[0].cloned())
    }
}
