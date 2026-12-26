//! The nodes that read, step over, cast and list `dynamic` values, and the
//! functions `entries` and `kind`.

use std::sync::Arc;

use crate::error::{ErrorKind, NqlError};
use crate::plan::functions::{Call, Doc, Function, Parameter};
use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::types::cardinality::{Alignment, Axis, Minted};
use crate::types::element::{FieldDef, Kind, PrimitiveType};
use crate::types::ty::{cardinality_of, element_kind, element_of, list_depth, wrap, NqlType};

/// The name of the type of semi-structured values.
pub const DYNAMIC_NAME: &str = "dynamic";

pub fn dynamic() -> PrimitiveType {
    PrimitiveType::new(DYNAMIC_NAME)
}

pub fn dynamic_type(optional: bool) -> NqlType {
    NqlType::new(dynamic(), optional)
}

/// Whether what is under all list levels of `ty` is `dynamic`.
pub fn is_dynamic(ty: &NqlType) -> bool {
    matches!(element_kind(ty), Kind::Primitive(p) if p.qualified_name() == DYNAMIC_NAME)
}

/// A node on `dynamic` values.
#[derive(Clone, Debug)]
pub enum DynamicNode {
    /// Field `field_name` of each dynamic element of `producer`: null where
    /// the element is not an object with that field, and read through arrays.
    Field {
        producer: NodeId,
        field_name: String,
    },
    /// The elements a step on one dynamic value binds: per row of `input`'s
    /// cardinality, an array's elements, any other value as the one element,
    /// and none for null. It adds an axis with a fresh alignment.
    Elements { input: NodeId },
    /// The result of a step on one dynamic value: per row of `input`'s
    /// cardinality, `value` (one per element of `Elements { input }`, or
    /// fewer after a filter) as a dynamic array where `input` is an array, and
    /// its one element, or null, where it is not.
    Collect { input: NodeId, value: NodeId },
    /// A cast from or to `dynamic`: the value `depth` levels in of `operand`
    /// as the output's type there, as a whole. A failure is an error value, or
    /// null under `cast_if`.
    Cast {
        operand: NodeId,
        cast_if: bool,
        depth: usize,
    },
    /// The `{key, value}` entries of each element of `operand` that is an
    /// object, and null for the others.
    Entries { operand: NodeId },
    /// What each element of `operand` holds, as text.
    KindOf { operand: NodeId },
}

/// The checks of a `DynamicNode`; a broken node is an internal bug.
pub(crate) fn check(plan: &Plan, node: &DynamicNode, output_type: &NqlType) {
    match node {
        DynamicNode::Field { producer, .. } => {
            assert!(
                is_dynamic(plan.ty(*producer)),
                "a dynamic field of a typed value"
            );
            assert!(is_dynamic(output_type));
            assert_eq!(list_depth(output_type), list_depth(plan.ty(*producer)));
        }
        DynamicNode::Elements { input } => {
            assert!(is_dynamic(plan.ty(*input)), "elements of a typed value");
            assert_eq!(list_depth(output_type), list_depth(plan.ty(*input)) + 1);
        }
        DynamicNode::Collect { input, value } => {
            assert!(is_dynamic(output_type));
            assert_eq!(list_depth(output_type), list_depth(plan.ty(*input)));
            assert!(list_depth(plan.ty(*value)) > list_depth(plan.ty(*input)));
        }
        DynamicNode::Cast { operand, depth, .. } => {
            assert!(*depth <= list_depth(plan.ty(*operand)));
            assert!(*depth <= list_depth(output_type));
        }
        DynamicNode::Entries { operand } => {
            assert!(is_dynamic(plan.ty(*operand)));
            assert_eq!(list_depth(output_type), list_depth(plan.ty(*operand)) + 1);
        }
        DynamicNode::KindOf { operand } => {
            assert!(is_dynamic(plan.ty(*operand)));
            assert_eq!(list_depth(output_type), list_depth(plan.ty(*operand)));
        }
    }
}

impl DynamicNode {
    /// The node's name in the text plan and the plan graph.
    pub fn name(&self) -> &'static str {
        match self {
            DynamicNode::Field { .. } => "dynamic_field",
            DynamicNode::Elements { .. } => "dynamic_elements",
            DynamicNode::Collect { .. } => "dynamic_collect",
            DynamicNode::Cast { cast_if: false, .. } => "cast",
            DynamicNode::Cast { cast_if: true, .. } => "cast?",
            DynamicNode::Entries { .. } => "entries",
            DynamicNode::KindOf { .. } => "kind",
        }
    }

    /// Replaces each node it reads by what `child` gives for it.
    pub fn map_children(&mut self, child: &mut dyn FnMut(NodeId) -> NodeId) {
        match self {
            DynamicNode::Field { producer, .. } => *producer = child(*producer),
            DynamicNode::Elements { input } => *input = child(*input),
            DynamicNode::Collect { input, value } => {
                *input = child(*input);
                *value = child(*value);
            }
            DynamicNode::Cast { operand, .. }
            | DynamicNode::Entries { operand }
            | DynamicNode::KindOf { operand } => *operand = child(*operand),
        }
    }

    /// The nodes it reads, each with its role.
    pub fn children(&self) -> Vec<(&'static str, NodeId)> {
        match self {
            DynamicNode::Field { producer, .. } => vec![("producer", *producer)],
            DynamicNode::Elements { input } => vec![("input", *input)],
            DynamicNode::Collect { input, value } => vec![("value", *value), ("input", *input)],
            DynamicNode::Cast { operand, .. }
            | DynamicNode::Entries { operand }
            | DynamicNode::KindOf { operand } => vec![("operand", *operand)],
        }
    }
}

/// `entries(d)` and `kind(d)`.
pub struct DynamicFunction {
    name: &'static str,
    parameters: Vec<Parameter>,
}

impl DynamicFunction {
    pub fn all() -> [Arc<DynamicFunction>; 2] {
        ["entries", "kind"].map(|name| {
            Arc::new(DynamicFunction {
                name,
                parameters: vec![Parameter::positional("operand", None)],
            })
        })
    }
}

impl Function for DynamicFunction {
    fn name(&self) -> &str {
        self.name
    }

    fn doc(&self) -> Option<Doc> {
        let (summary, example) = match self.name {
            "entries" => (
                "The keys and values of a dynamic object, as a list.",
                "entries({a: 1, b: 2}::dynamic)",
            ),
            "kind" => (
                "What a dynamic value is: int, text, list, object and so on.",
                "kind(\"x\"::dynamic)",
            ),
            _ => return None,
        };
        Some(Doc { summary, example })
    }

    fn signatures_parameters(&self) -> Vec<&[Parameter]> {
        vec![&self.parameters]
    }

    /// Both apply to each element of their operand. `entries` gives a list
    /// that is null for what is not an object.
    fn build(self: Arc<Self>, call: &mut dyn Call) -> Result<NodeId, NqlError> {
        let operand = call.argument("operand")?;
        let operand_type = call.plan().ty(operand.node).clone();
        if !is_dynamic(&operand_type) {
            return Err(NqlError::new(
                ErrorKind::Annotation,
                format!("function '{}' takes a dynamic value", self.name),
                call.span(),
            ));
        }
        let optional = element_of(&operand_type).optional;
        let mut cardinality = cardinality_of(&operand_type);
        let (node, element) = if self.name == "entries" {
            cardinality.push(Axis::new(Alignment::minted(Minted::Dynamic), true));
            let text = PrimitiveType::new("text");
            let entry = NqlType::structure(
                vec![
                    FieldDef::new("key", NqlType::new(text, false)),
                    FieldDef::new("value", dynamic_type(true)),
                ],
                false,
            );
            let operand = operand.node;
            (DynamicNode::Entries { operand }, entry)
        } else {
            let text = NqlType::new(PrimitiveType::new("text"), optional);
            let operand = operand.node;
            (DynamicNode::KindOf { operand }, text)
        };
        Ok(call.add(NodeKind::Dynamic(node), wrap(element, &cardinality)))
    }
}
