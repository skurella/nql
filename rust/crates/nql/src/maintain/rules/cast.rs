//! A cast without a conversion keeps the operand, but where a null it may hold
//! is not one the target may: then the value is an error, or null under `::?`.

use super::{diff, extend, way, At, Forward, Look, Rule, Updated, When};
use crate::change::{Change, Held, Step};
use crate::exec::cast_whole;
use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::types::element::Kind;
use crate::types::ty::{strip, NqlType};

pub(super) struct Cast {
    depth: usize,
    inputs: [NodeId; 1],
    target: NqlType,
    cast_if: bool,
    can_fail: bool,
}

impl Cast {
    pub fn new(plan: &Plan, node: NodeId) -> Cast {
        let NodeKind::Cast {
            operand,
            cast_if,
            depth,
            ..
        } = plan.kind(node)
        else {
            panic!("not a cast");
        };
        let target = strip(plan.ty(node), *depth).clone();
        Cast {
            depth: *depth,
            inputs: [*operand],
            can_fail: allows_more_nulls(strip(plan.ty(*operand), *depth), &target),
            target,
            cast_if: *cast_if,
        }
    }
}

/// Whether `source` may be a null, at the value or at a list level inside it,
/// where `target` may not.
fn allows_more_nulls(source: &NqlType, target: &NqlType) -> bool {
    if source.optional && !target.optional {
        return true;
    }
    match (&source.kind, &target.kind) {
        (Kind::List(source), Kind::List(target)) => allows_more_nulls(&source.item, &target.item),
        _ => false,
    }
}

impl Rule for Cast {
    fn depth(&self) -> usize {
        self.depth
    }

    fn inputs(&self) -> &[NodeId] {
        &self.inputs
    }

    fn columnar(&self) -> bool {
        true
    }

    fn combine(&self, values: &[Held], _look: &Look, _when: When) -> Held {
        let operand = values[0].clone();
        if !self.can_fail {
            return operand;
        }
        let value = operand.to_value();
        let cast = cast_whole(&value, None, &self.target, self.cast_if);
        match cast == value {
            true => operand,
            false => Held::new(cast, &self.target),
        }
    }

    fn forward(&self, at: At, rest: &[Step], _look: &Look, _when: When) -> Option<Forward> {
        let operand = || Forward::Value(self.inputs[0], extend(&way(at.row), rest));
        (!self.can_fail).then(operand)
    }

    fn update(&self, at: At, changes: &[Option<&Change>], look: &Look) -> Updated {
        if !self.can_fail {
            return Updated::Change(changes[0].cloned());
        }
        let before = look.row(self, at, When::Before);
        Updated::Change(diff(&before, &look.row(self, at, When::After)))
    }
}
