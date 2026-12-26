//! The rule of every node without one of its own: the executor's kernel on
//! the row's inputs, compared with what it gave before. A list's ids are its
//! indexes, except where it has its input's alignment: then it keeps that
//! list's ids.

use super::{At, Look, Reads, Rule, SourceId, Updated, When};
use crate::change::{Change, Held, Key, Rows};
use crate::maintain::motion::{per_row, Motion};
use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::plan::ops::Operation;
use crate::plan::slots::slots;
use crate::types::cardinality::Alignment;
use crate::types::element::Kind;
use crate::types::ty::{list_depth, strip, NqlType};
use crate::types::value::Value;

pub(super) struct Default {
    node: NodeId,
    depth: usize,
    inputs: Vec<NodeId>,
    sources: Vec<SourceId>,
    /// The node's type, and each input's.
    full: (NqlType, Vec<NqlType>),
    /// The type of one row's value, and of each input's.
    element: NqlType,
    input_types: Vec<NqlType>,
}

impl Default {
    pub fn new(plan: &Plan, node: NodeId, reads: &Reads) -> Default {
        let depth = applied_depth(plan, node);
        let mut inputs = match reads.bodies.get(&node) {
            Some(read) => read.clone(),
            None => slots(plan.kind(node)).iter().map(|s| s.child).collect(),
        };
        let mut seen = Vec::new();
        inputs.retain(|input| {
            let new = !seen.contains(input);
            seen.push(*input);
            new
        });
        Default {
            node,
            depth,
            sources: reads.others.get(&node).cloned().unwrap_or_default(),
            full: (
                plan.ty(node).clone(),
                inputs.iter().map(|&input| plan.ty(input).clone()).collect(),
            ),
            element: strip(plan.ty(node), depth).clone(),
            input_types: inputs
                .iter()
                .map(|&input| strip(plan.ty(input), depth).clone())
                .collect(),
            inputs,
        }
    }
}

impl Default {
    /// The kernel on the inputs' values `levels` axes above its rows, whose
    /// types are `element` and `types`.
    fn run(
        &self,
        inputs: &[Held],
        levels: usize,
        (element, types): (&NqlType, &[NqlType]),
        look: &Look,
        when: When,
    ) -> Held {
        let values: Vec<(NodeId, Value)> = self
            .inputs
            .iter()
            .zip(inputs)
            .map(|(&input, held)| (input, held.to_value()))
            .collect();
        // Values above the rows are wrapped that much less.
        let depth = self.depth - levels;
        let result = look.evaluate(self.node, depth, &values, &self.sources, when);
        let mut result = Held::new(result, element);
        if list_depth(element) > 0 || matches!(element.kind, Kind::Struct(_)) {
            let candidates: Vec<(&NqlType, &Held)> = types.iter().zip(inputs).collect();
            adopt(&mut result, element, &candidates);
        }
        // A session keeps its id as others come and go: its start.
        if matches!(
            look.plan.kind(self.node),
            NodeKind::Apply {
                operation: Operation::Sessions { .. },
                ..
            }
        ) {
            by_start(&mut result, levels);
        }
        result
    }
}

/// The number of axes of `K` that the executor applies `node` over.
fn applied_depth(plan: &Plan, node: NodeId) -> usize {
    use crate::plan::dynamic::DynamicNode;
    let depth = |node: NodeId| list_depth(plan.ty(node));
    match plan.kind(node) {
        NodeKind::Link { producer, .. } => depth(*producer),
        NodeKind::Aggregate { .. } => plan.context_depth(node),
        NodeKind::Cast { depth, .. } | NodeKind::Apply { depth, .. } => *depth,
        NodeKind::GroupBy { .. } | NodeKind::Flatten { .. } => depth(node) - 1,
        NodeKind::Coalesce { .. } | NodeKind::HasValue { .. } | NodeKind::StructType { .. } => {
            depth(node)
        }
        NodeKind::Dynamic(dynamic) => match dynamic {
            DynamicNode::Field { producer, .. } => depth(*producer),
            DynamicNode::Elements { input } | DynamicNode::Collect { input, .. } => depth(*input),
            DynamicNode::Cast { depth, .. } => *depth,
            DynamicNode::Entries { operand } | DynamicNode::KindOf { operand } => depth(*operand),
        },
        // Its body reads what has other axes, so it is run for all rows at
        // once.
        NodeKind::Recurse { .. } => 0,
        other => panic!("{other:?} has a rule of its own"),
    }
}

impl Rule for Default {
    /// A list at a row that is there changes, or a source read besides does.
    fn computes_again(&self, inputs: &[&Motion]) -> bool {
        let lists = inputs.iter().zip(&self.input_types);
        let mut changed = lists.filter(|(motion, _)| motion.stirs(self.depth));
        changed.any(|(_, ty)| list_depth(ty) > 0) || !self.sources.is_empty()
    }

    fn motion(&self, inputs: &[&Motion]) -> Option<Motion> {
        self.sources.is_empty().then(|| {
            per_row(inputs, self.depth, &|row| {
                let changes = row.iter().any(|input| input.changes());
                Motion::shaped(&self.element, changes)
            })
        })
    }

    fn needs(&self, inputs: &[&Motion], needed: bool) -> Vec<bool> {
        let stirs = inputs.iter().any(|input| input.stirs(self.depth));
        let asked = needed || stirs || !self.sources.is_empty();
        vec![asked; inputs.len()]
    }

    fn depth(&self) -> usize {
        self.depth
    }

    fn inputs(&self) -> &[NodeId] {
        &self.inputs
    }

    fn sources(&self) -> &[SourceId] {
        &self.sources
    }

    fn columnar(&self) -> bool {
        true
    }

    fn combine(&self, inputs: &[Held], look: &Look, when: When) -> Held {
        self.run(inputs, 0, (&self.element, &self.input_types), look, when)
    }

    /// The kernel runs once over all the rows.
    fn columns(&self, inputs: Vec<Held>, levels: usize, look: &Look, when: When) -> Held {
        let above = self.depth - levels;
        let element = strip(&self.full.0, above);
        let types: Vec<NqlType> = self
            .full
            .1
            .iter()
            .map(|ty| strip(ty, above).clone())
            .collect();
        self.run(&inputs, levels, (element, &types), look, when)
    }

    fn update(&self, at: At, _changes: &[Option<&Change>], look: &Look) -> Updated {
        Updated::compared(self, at, look)
    }
}

/// Gives each list of sessions `levels` lists into `value` their starts as
/// ids and places.
fn by_start(value: &mut Held, levels: usize) {
    let Held::List(rows) = value else {
        return;
    };
    let found = rows.iter().map(|(id, place, item)| {
        let mut item = item.clone();
        match levels {
            0 => {
                let Held::Struct(fields) = &item else {
                    return (id, place, item);
                };
                let start = Key::of_value(&fields[0].to_value());
                (start.clone(), start, item)
            }
            _ => {
                by_start(&mut item, levels - 1);
                (id, place, item)
            }
        }
    });
    *rows = Rows::from_keyed(found);
}

/// Gives each list of `value`, of type `ty`, the ids of the list of
/// `candidates` that has its alignment: the same rows in the same order.
fn adopt(value: &mut Held, ty: &NqlType, candidates: &[(&NqlType, &Held)]) {
    match (&ty.kind, value) {
        (Kind::Struct(structure), Held::Struct(fields)) => {
            let mut adopted = fields.to_vec();
            for (field, def) in adopted.iter_mut().zip(&structure.fields) {
                adopt(field, &def.ty, candidates);
            }
            *fields = adopted.into();
        }
        (Kind::List(list), Held::List(rows)) => {
            let mut aligned: Vec<(&NqlType, &Rows)> = Vec::new();
            for &(ty, held) in candidates {
                find(&list.alignment, ty, held, &mut aligned);
            }
            aligned.retain(|(_, other)| other.len() == rows.len());

            // The elements, each with what the aligned lists have at its row.
            let sides: Vec<Vec<(&NqlType, &Held)>> = aligned
                .iter()
                .map(|(ty, other)| other.values().map(|v| (*ty, v)).collect())
                .collect();
            let mut items: Vec<Held> = rows.values().cloned().collect();
            for (index, item) in items.iter_mut().enumerate() {
                let mut below: Vec<(&NqlType, &Held)> =
                    sides.iter().map(|side| side[index]).collect();
                below.extend_from_slice(candidates);
                adopt(item, &list.item, &below);
            }
            *rows = match aligned.first() {
                Some((_, other)) => Rows::from_keyed(
                    other
                        .iter()
                        .zip(items)
                        .map(|((id, place, _), item)| (id, place, item)),
                ),
                None => Rows::from_items(items),
            };
        }
        _ => {}
    }
}

/// The lists of `alignment` in `held`, through structs but not lists, each
/// with its element type.
fn find<'v>(
    alignment: &Alignment,
    ty: &'v NqlType,
    held: &'v Held,
    found: &mut Vec<(&'v NqlType, &'v Rows)>,
) {
    match (&ty.kind, held) {
        (Kind::Struct(structure), Held::Struct(fields)) => {
            for (field, def) in fields.iter().zip(&structure.fields) {
                find(alignment, &def.ty, field, found);
            }
        }
        (Kind::List(list), Held::List(rows)) if list.alignment == *alignment => {
            found.push((&list.item, rows));
        }
        _ => {}
    }
}
