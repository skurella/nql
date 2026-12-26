//! A literal, which never changes.

use super::{At, Look, Rule, Updated, When};
use crate::change::{Change, Held};
use crate::maintain::motion::Motion;
use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::types::ty::NqlType;

pub(super) struct Literal {
    value: Held,
    ty: NqlType,
}

impl Literal {
    pub fn new(plan: &Plan, node: NodeId) -> Literal {
        let NodeKind::Literal { value } = plan.kind(node) else {
            panic!("not a literal");
        };
        Literal {
            value: Held::new(value.clone(), plan.ty(node)),
            ty: plan.ty(node).clone(),
        }
    }
}

impl Rule for Literal {
    fn motion(&self, _inputs: &[&Motion]) -> Option<Motion> {
        Some(Motion::still(&self.ty))
    }

    fn depth(&self) -> usize {
        0
    }

    fn inputs(&self) -> &[NodeId] {
        &[]
    }

    fn memoized(&self) -> bool {
        false
    }

    fn value(&self, _at: At, _look: &Look, _when: When) -> Held {
        self.value.clone()
    }

    fn update(&self, _at: At, _changes: &[Option<&Change>], _look: &Look) -> Updated {
        Updated::Change(None)
    }
}
