//! A call of a scalar function, called again for a touched row.

use super::{way, At, Look, Rule, Updated, When};
use crate::change::{Change, Held};
use crate::exec::attempt;
use crate::maintain::motion::{per_row, Motion};
use crate::plan::functions::ScalarSignature;
use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::types::ty::{list_depth, strip, NqlType};
use crate::types::value::Value;

pub(super) struct Function {
    depth: usize,
    arguments: Vec<NodeId>,
    signature: ScalarSignature,
    element: NqlType,
}

impl Function {
    pub fn new(plan: &Plan, node: NodeId) -> Function {
        let NodeKind::Function {
            signature,
            arguments,
        } = plan.kind(node)
        else {
            panic!("not a function");
        };
        let depth = list_depth(plan.ty(node));
        Function {
            depth,
            arguments: arguments.clone(),
            signature: signature.clone(),
            element: strip(plan.ty(node), depth).clone(),
        }
    }
}

impl Rule for Function {
    fn motion(&self, inputs: &[&Motion]) -> Option<Motion> {
        Some(per_row(inputs, self.depth, &|row| {
            let changes = row.iter().any(|argument| argument.changes());
            Motion::shaped(&self.element, changes)
        }))
    }

    fn needs(&self, inputs: &[&Motion], needed: bool) -> Vec<bool> {
        let stirs = inputs.iter().any(|input| input.stirs(self.depth));
        vec![needed || stirs; inputs.len()]
    }

    fn depth(&self) -> usize {
        self.depth
    }

    fn inputs(&self) -> &[NodeId] {
        &self.arguments
    }

    fn value(&self, at: At, look: &Look, when: When) -> Held {
        let row = way(at.row);
        let values: Vec<Value> = self
            .arguments
            .iter()
            .map(|&argument| look.get(argument, &row, when).to_value())
            .collect();

        // An error, then a null, decides where the function does not take them.
        if !self.signature.function.takes_null_and_error_elements {
            if let Some(error) = values.iter().find(|v| matches!(v, Value::Error(_))) {
                return Held::Value(error.clone());
            }
            if values.contains(&Value::Null) {
                return Held::Value(Value::Null);
            }
        }
        let values: Vec<&Value> = values.iter().collect();
        let result = attempt(self.signature.signature().kernel.call(&values));
        Held::new(result, &self.element)
    }

    fn update(&self, at: At, _changes: &[Option<&Change>], look: &Look) -> Updated {
        Updated::compared(self, at, look)
    }
}
