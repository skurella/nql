//! A projection: the value, or null where the input is.

use super::{extend, way, At, Forward, Look, Rule, Updated, When};
use crate::change::{Change, Held, Step};
use crate::maintain::motion::{per_row, Motion};
use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::types::ty::is_optional_at;
use crate::types::value::Value;

pub(super) struct Projection {
    depth: usize,
    /// Whether a row of the input can be a null.
    optional: bool,
    /// The value, then the input.
    inputs: [NodeId; 2],
}

impl Projection {
    pub fn new(plan: &Plan, node: NodeId) -> Projection {
        let NodeKind::Projection {
            input,
            value,
            depth,
        } = plan.kind(node)
        else {
            panic!("not a projection");
        };
        Projection {
            depth: *depth,
            optional: is_optional_at(plan.ty(*input), *depth),
            inputs: [*value, *input],
        }
    }

    fn is_null(&self, at: At, look: &Look, when: When) -> bool {
        if !self.optional {
            return false;
        }
        matches!(
            look.absent(self.inputs[1], &way(at.row), when),
            Some(Value::Null)
        )
    }
}

impl Rule for Projection {
    fn motion(&self, inputs: &[&Motion]) -> Option<Motion> {
        Some(per_row(inputs, self.depth, &|row| {
            let (value, input) = (row[0], row[1]);
            let mut value = value.clone();
            value.replaced |= input.replaced;
            value.fails |= input.fails;
            value
        }))
    }

    /// The input is only asked whether it is null, and only where it can be.
    fn needs(&self, inputs: &[&Motion], needed: bool) -> Vec<bool> {
        let stirs = inputs.iter().any(|input| input.stirs(self.depth));
        let replaced = inputs[1].stirs(self.depth);
        vec![
            needed || (self.optional && replaced),
            needed || (self.optional && stirs),
        ]
    }

    fn chooses(&self) -> Vec<NodeId> {
        match self.optional {
            true => vec![self.inputs[1]],
            false => Vec::new(),
        }
    }

    fn depth(&self) -> usize {
        self.depth
    }

    fn inputs(&self) -> &[NodeId] {
        &self.inputs
    }

    /// Only where the input is null: otherwise the value is forwarded.
    fn value(&self, _at: At, _look: &Look, _when: When) -> Held {
        Held::Value(Value::Null)
    }

    fn columnar(&self) -> bool {
        true
    }

    fn combine(&self, values: &[Held], _look: &Look, _when: When) -> Held {
        match values[1].is_null() {
            true => Held::Value(Value::Null),
            false => values[0].clone(),
        }
    }

    fn forward(&self, at: At, rest: &[Step], look: &Look, when: When) -> Option<Forward> {
        let value = || Forward::Value(self.inputs[0], extend(&way(at.row), rest));
        (!self.is_null(at, look, when)).then(value)
    }

    fn update(&self, at: At, changes: &[Option<&Change>], look: &Look) -> Updated {
        let (value, input) = (changes[0], changes[1]);
        // Only a whole change of the input makes it null or not.
        let replaced = matches!(input, Some(Change::Set(_)));
        if value.is_none() && !replaced {
            return Updated::Change(None);
        }
        let is_null = self.is_null(at, look, When::After);
        let was_null = match replaced {
            true => self.is_null(at, look, When::Before),
            false => is_null,
        };
        Updated::Change(match (was_null, is_null) {
            (true, true) => None,
            (false, true) => Some(Change::Set(Held::Value(Value::Null))),
            (true, false) => {
                let value = look.get(self.inputs[0], &way(at.row), When::After);
                Some(Change::Set(value))
            }
            (false, false) => value.cloned(),
        })
    }
}
