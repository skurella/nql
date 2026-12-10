//! The LQP: nodes in a vector, and the checks each node makes on
//! construction (docs/implementation/lqp.md).

use crate::plan::catalog::Conversion;
use crate::plan::functions::{AggregateSignature, BinaryOp, OpSignature, UnaryOp};
use crate::plan::slots::slots;
use crate::types::alignments::{alignments_of, first_lists};
use crate::types::cardinality::{
    has_alignment, prefix, same_alignment, same_axis, same_cardinality, same_cardinality_with,
    suffix, Axis, Minted,
};
use crate::types::element::{Element, PrimitiveType, StructType};
use crate::types::ty::{
    common_type, effective_field_type, is_optional_at, is_optional_from, present_at,
    relative_field_type, same_element, same_type, same_type_with, NqlType,
};
use crate::types::value::Value;

/// The position of a node in its `Plan`. Children are always added before
/// their parents, so id order is a topological order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId(pub u32);

impl NodeId {
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

/// One node of the plan: what it computes, and its type.
#[derive(Clone, Debug)]
pub struct Node {
    pub kind: NodeKind,
    pub output_type: NqlType,
}

/// What a node computes, one variant per node class. Edges are `NodeId`s.
#[derive(Clone, Debug)]
pub enum NodeKind {
    /// A literal. Its value is an `Int`, `Float`, `Text` or `Bool`.
    Literal { value: Value },
    /// Assembles a struct from a set of named fields. Covers both struct
    /// literals and projections over a named input. For singleton output
    /// (empty output cardinality), `input` is None and the fields reach
    /// their data through field accesses (or direct edges for sibling
    /// refs). For table output, `input` carries the producing node and
    /// serves as a uniform shape source: used by the executor when fields
    /// don't naturally cover the input (`customers.{}`) and as the donor for
    /// the lifts of names and literals in its fields. Its cardinality is the
    /// output's.
    ///
    /// Only a projection without fields may have an input with more axes
    /// than its output; it then gives one empty struct per row of the
    /// output's axes. That is the donor for a step whose elements are
    /// themselves lists.
    Projection {
        fields: Vec<(String, NodeId)>,
        input: Option<NodeId>,
    },
    /// A list literal `[e1, e2, ...]`: per row of the enclosing context `K`,
    /// the list of its elements' values, in the written order. `depth` is
    /// the length of `K`, and every element starts with `K`. The output is
    /// at `K`, then the list's own axis, then the elements' axes past `K`.
    /// Its type past the list's axis is the elements' common type: optional
    /// wherever one of them is. The node mints a fresh alignment for every
    /// axis past `K`, those inside struct fields included.
    ListLiteral { elements: Vec<NodeId>, depth: usize },
    /// Reads one field of a complex-typed producer. Appears wherever a
    /// consumer crosses an operator boundary to destructure a complex value.
    /// Sibling refs inside a struct resolve to the bound node directly.
    FieldAccess {
        producer: NodeId,
        field_name: String,
    },
    /// Materializes a producer at the cardinality of `donor`, followed by
    /// the producer's levels past `zip_depth`. The first `zip_depth` levels
    /// of producer and donor are paired (zipped); the producer is repeated
    /// (broadcast) over the donor's remaining levels.
    Lift {
        producer: NodeId,
        donor: NodeId,
        zip_depth: usize,
    },
    /// Selects elements from `input` using a bool predicate, one per row of
    /// the predicate's cardinality: a prefix of the input's, whose last axis
    /// is the one filtered. Every other axis of the input is kept; the
    /// filtered axis gets a fresh alignment because the row set changes.
    Filter { input: NodeId, predicate: NodeId },
    /// Partitions `input` rows by `key`, a projection over `input` giving
    /// one key struct per row. Each output row is `{key, value}`.
    GroupBy { input: NodeId, key: NodeId },
    /// Concatenates every axis of `input` past the enclosing context `K`
    /// into one list, once per row of `K`.
    Flatten { input: NodeId },
    /// A named catalog lookup; the value is resolved at execution time.
    Scan { key: String },
    /// `left op right`, through the chosen signature of the operator.
    BinaryExpr {
        signature: OpSignature<BinaryOp>,
        left: NodeId,
        right: NodeId,
    },
    /// `op operand`, through the chosen signature of the operator.
    UnaryExpr {
        signature: OpSignature<UnaryOp>,
        operand: NodeId,
    },
    /// Reduces `operand` along its first axis past the aggregate's enclosing
    /// context `K`, once per row of `K`.
    Aggregate {
        signature: AggregateSignature,
        operand: NodeId,
    },
    /// Each element of `operand`, at every level of its lists, converted by
    /// `conversion`.
    Cast {
        operand: NodeId,
        conversion: Conversion,
        cast_if: bool,
    },
    /// `value ?? fallback`.
    Coalesce { value: NodeId, fallback: NodeId },
    /// `has_value(operand)`.
    HasValue { operand: NodeId },
    /// `operand!`: `operand` with its value `depth` levels in present; null
    /// there is an execution error.
    AssertPresent { operand: NodeId, depth: usize },
}

/// The nodes of a plan, in a vector. Nodes built and then not used stay in
/// the vector, unreachable from the root.
#[derive(Clone, Debug, Default)]
pub struct Plan {
    pub nodes: Vec<Node>,
}

impl Plan {
    pub fn new() -> Plan {
        Plan::default()
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    pub fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id.index()]
    }

    pub fn kind(&self, id: NodeId) -> &NodeKind {
        &self.nodes[id.index()].kind
    }

    pub fn ty(&self, id: NodeId) -> &NqlType {
        &self.nodes[id.index()].output_type
    }

    /// Adds a node, after running the checks of its class (Python's
    /// `__post_init__`); a broken node is an internal bug and panics.
    pub fn add(&mut self, kind: NodeKind, output_type: NqlType) -> NodeId {
        for slot in slots(&kind) {
            assert!(
                slot.child.index() < self.nodes.len(),
                "a node reads {:?}, which is not in the plan",
                slot.child
            );
        }
        check_node(self, &kind, &output_type);
        let id = NodeId(u32::try_from(self.nodes.len()).expect("plan has too many nodes"));
        self.nodes.push(Node { kind, output_type });
        id
    }

    /// The length of the enclosing context `K` of the aggregate node `id`.
    pub fn context_depth(&self, id: NodeId) -> usize {
        match self.kind(id) {
            NodeKind::Aggregate { operand, .. } => {
                aggregate_context_depth(&self.ty(id).cardinality, &self.ty(*operand).cardinality)
            }
            other => panic!("context_depth of a node that is not an aggregate: {other:?}"),
        }
    }
}

/// The length of the enclosing context `K` of an aggregate: the output's and
/// the operand's cardinalities agree up to there. Past it the operand has
/// the folded axis, and the output the result's own axes, if any, whose
/// first is fresh.
pub fn aggregate_context_depth(output_cardinality: &[Axis], operand_cardinality: &[Axis]) -> usize {
    for (depth, (output_axis, operand_axis)) in output_cardinality
        .iter()
        .zip(operand_cardinality)
        .enumerate()
    {
        if !same_axis(output_axis, operand_axis) {
            return depth;
        }
    }
    output_cardinality.len().min(operand_cardinality.len())
}

/// Whether `elements` are exactly the primitives `parameters`.
fn takes(parameters: &[PrimitiveType], elements: &[&Element]) -> bool {
    parameters.len() == elements.len()
        && parameters
            .iter()
            .zip(elements)
            .all(|(p, e)| e.is_primitive(p))
}

fn check_node(plan: &Plan, kind: &NodeKind, output_type: &NqlType) {
    match kind {
        NodeKind::Literal { .. } => {
            assert!(!output_type.optional, "LiteralNode output is optional");
        }
        NodeKind::Projection { fields, input } => {
            check_projection(plan, output_type, fields, *input)
        }
        NodeKind::ListLiteral { elements, depth } => {
            check_list_literal(plan, output_type, elements, *depth)
        }
        NodeKind::FieldAccess {
            producer,
            field_name,
        } => check_field_access(plan, output_type, *producer, field_name),
        NodeKind::Lift {
            producer,
            donor,
            zip_depth,
        } => check_lift(plan, output_type, *producer, *donor, *zip_depth),
        NodeKind::Filter { input, predicate } => {
            check_filter(plan, output_type, *input, *predicate)
        }
        NodeKind::GroupBy { input, key } => check_group_by(plan, output_type, *input, *key),
        NodeKind::Flatten { input } => check_flatten(plan, output_type, *input),
        NodeKind::Scan { .. } => {}
        NodeKind::BinaryExpr {
            signature,
            left,
            right,
        } => check_binary_expr(plan, output_type, signature, *left, *right),
        NodeKind::UnaryExpr { signature, operand } => {
            check_unary_expr(plan, output_type, signature, *operand)
        }
        NodeKind::Aggregate { signature, operand } => {
            check_aggregate(plan, output_type, signature, *operand)
        }
        NodeKind::Cast {
            operand,
            conversion,
            cast_if,
        } => check_cast(plan, output_type, *operand, conversion, *cast_if),
        NodeKind::Coalesce { value, fallback } => {
            check_coalesce(plan, output_type, *value, *fallback)
        }
        NodeKind::HasValue { operand } => check_has_value(plan, output_type, *operand),
        NodeKind::AssertPresent { operand, depth } => {
            check_assert_present(plan, output_type, *operand, *depth)
        }
    }
}

fn check_projection(
    plan: &Plan,
    output_type: &NqlType,
    fields: &[(String, NodeId)],
    input: Option<NodeId>,
) {
    let output_cardinality = &output_type.cardinality;
    if !output_cardinality.is_empty() {
        assert!(
            input.is_some(),
            "a projection with table output {output_cardinality:?} needs an input"
        );
    } else if let Some(input) = input {
        panic!(
            "a projection with single-struct output takes no input, got one at {:?}",
            plan.ty(input).cardinality
        );
    }
    if let Some(input) = input {
        let input_cardinality = &plan.ty(input).cardinality;
        if !fields.is_empty() {
            assert!(
                same_cardinality(input_cardinality, output_cardinality),
                "ProjectionNode input {input_cardinality:?} differs from output \
                 {output_cardinality:?}"
            );
        } else {
            assert!(
                same_cardinality(
                    prefix(input_cardinality, output_cardinality.len()),
                    output_cardinality
                ),
                "ProjectionNode input {input_cardinality:?} does not start with output \
                 {output_cardinality:?}"
            );
        }
    }
    assert!(
        !output_type.optional,
        "ProjectionNode output struct is optional"
    );
    for (name, field) in fields {
        let field_cardinality = &plan.ty(*field).cardinality;
        assert!(
            same_cardinality(
                prefix(field_cardinality, output_cardinality.len()),
                output_cardinality
            ),
            "ProjectionNode field {name:?} at {field_cardinality:?} \
             does not start with output {output_cardinality:?}"
        );
    }
}

fn check_list_literal(plan: &Plan, output_type: &NqlType, elements: &[NodeId], depth: usize) {
    let output_cardinality = &output_type.cardinality;
    assert!(!elements.is_empty(), "ListLiteralNode has no elements");
    assert!(
        depth < output_cardinality.len(),
        "ListLiteralNode depth {depth} leaves no list axis in {output_cardinality:?}"
    );

    // Every element starts with `K`.
    let context = &output_cardinality[..depth];
    for element in elements {
        let element_cardinality = &plan.ty(*element).cardinality;
        assert!(
            same_cardinality(prefix(element_cardinality, depth), context),
            "ListLiteralNode element at {element_cardinality:?} \
             does not start with its context {context:?}"
        );
    }
    let element_types: Vec<NqlType> = elements
        .iter()
        .map(|element| relative_field_type(plan.ty(*element), context))
        .collect();
    let common = common_type(&element_types, Minted::Literal)
        .expect("ListLiteralNode elements have no common type");

    // The list itself is present, and holds the elements' common type.
    assert!(
        !output_cardinality[depth].optional,
        "ListLiteralNode list is optional"
    );
    let output_element_type = relative_field_type(output_type, &output_cardinality[..depth + 1]);
    assert!(
        same_type_with(&output_element_type, &common, false, true),
        "ListLiteralNode output is not its elements' common type"
    );

    // Every alignment past `K` is minted here, each for one axis.
    let mut minted = vec![output_cardinality[depth].alignment.clone()];
    minted.extend(alignments_of(&output_element_type));
    for (index, alignment) in minted.iter().enumerate() {
        for other in &minted[index + 1..] {
            assert!(
                !same_alignment(alignment, other),
                "ListLiteralNode mints one alignment for two axes"
            );
        }
        assert!(
            alignment.minted_as() == Some(Minted::Literal),
            "ListLiteralNode axis is not minted as literal"
        );
        for element in elements {
            let element_alignments = alignments_of(plan.ty(*element));
            assert!(
                !element_alignments
                    .iter()
                    .any(|other| same_alignment(alignment, other)),
                "ListLiteralNode does not mint a fresh alignment"
            );
        }
    }
}

fn check_field_access(plan: &Plan, output_type: &NqlType, producer: NodeId, field_name: &str) {
    let producer_type = plan.ty(producer);
    let producer_cardinality = &producer_type.cardinality;
    let output_cardinality = &output_type.cardinality;
    assert!(
        same_cardinality(
            prefix(output_cardinality, producer_cardinality.len()),
            producer_cardinality
        ),
        "FieldAccessNode output {output_cardinality:?} \
         does not start with producer {producer_cardinality:?}"
    );
    let Element::Struct(producer_struct) = &producer_type.element else {
        panic!("FieldAccessNode producer is not a struct");
    };
    let field_type = &producer_struct.get_field(field_name).ty;
    assert!(
        same_type(
            output_type,
            &effective_field_type(field_type, producer_type)
        ),
        "FieldAccessNode output is not the effective type of field {field_name:?}"
    );
}

fn check_lift(
    plan: &Plan,
    output_type: &NqlType,
    producer: NodeId,
    donor: NodeId,
    zip_depth: usize,
) {
    let producer_cardinality = &plan.ty(producer).cardinality;
    let donor_cardinality = &plan.ty(donor).cardinality;
    assert!(
        zip_depth < donor_cardinality.len(),
        "zip_depth {zip_depth} leaves no donor level to add to {donor_cardinality:?}"
    );
    assert!(
        same_cardinality(
            prefix(producer_cardinality, zip_depth),
            prefix(donor_cardinality, zip_depth)
        ),
        "producer {producer_cardinality:?} and donor {donor_cardinality:?} \
         differ in their first {zip_depth} levels"
    );
    let mut expected = donor_cardinality.clone();
    expected.extend_from_slice(suffix(producer_cardinality, zip_depth));
    assert!(
        same_cardinality(&output_type.cardinality, &expected),
        "LiftNode output {:?} inconsistent with producer {producer_cardinality:?}, \
         donor {donor_cardinality:?} and zip_depth {zip_depth}",
        output_type.cardinality
    );
    assert!(
        output_type.optional == plan.ty(producer).optional,
        "LiftNode output element optional differs from its producer's"
    );
}

fn check_filter(plan: &Plan, output_type: &NqlType, input: NodeId, predicate: NodeId) {
    let input_type = plan.ty(input);
    let input_cardinality = &input_type.cardinality;
    let predicate_cardinality = &plan.ty(predicate).cardinality;
    let output_cardinality = &output_type.cardinality;
    // The predicate is at a non-empty prefix of the input's axes.
    assert!(
        !input_cardinality.is_empty(),
        "FilterNode input has empty cardinality"
    );
    assert!(
        !predicate_cardinality.is_empty(),
        "FilterNode predicate has empty cardinality"
    );
    let rows = predicate_cardinality.len();
    assert!(
        same_cardinality(predicate_cardinality, prefix(input_cardinality, rows)),
        "FilterNode predicate at {predicate_cardinality:?} does not start \
         input {input_cardinality:?}"
    );
    // Every axis but the filtered one, the predicate's last, is kept.
    assert!(
        output_cardinality.len() == input_cardinality.len()
            && same_cardinality(
                prefix(output_cardinality, rows - 1),
                prefix(input_cardinality, rows - 1)
            )
            && same_cardinality(
                suffix(output_cardinality, rows),
                suffix(input_cardinality, rows)
            ),
        "FilterNode output {output_cardinality:?} does not keep the other axes \
         of input {input_cardinality:?}"
    );
    // The filtered axis gets a fresh alignment.
    assert!(
        !has_alignment(input_cardinality, &output_cardinality[rows - 1].alignment),
        "FilterNode output {output_cardinality:?} does not mint a fresh alignment \
         for axis {} of input {input_cardinality:?}",
        rows - 1
    );
    assert!(
        output_type.optional == input_type.optional,
        "FilterNode output element optional differs from its input's"
    );
    assert!(
        output_cardinality[rows - 1].optional == input_cardinality[rows - 1].optional,
        "FilterNode output list optional differs from its input's"
    );
    assert!(
        !plan.ty(predicate).optional,
        "FilterNode predicate is optional"
    );
    assert!(
        output_cardinality[rows - 1].alignment.minted_as() == Some(Minted::Rows),
        "FilterNode output is not minted as rows"
    );
}

fn check_group_by(plan: &Plan, output_type: &NqlType, input: NodeId, key: NodeId) {
    let input_type = plan.ty(input);
    let input_cardinality = &input_type.cardinality;
    let key_type = plan.ty(key);
    let key_cardinality = &key_type.cardinality;
    let output_cardinality = &output_type.cardinality;
    assert!(
        same_cardinality(key_cardinality, input_cardinality),
        "GroupByNode key at {key_cardinality:?} differs from input {input_cardinality:?}"
    );
    assert!(
        !output_cardinality.is_empty(),
        "GroupByNode output has empty cardinality"
    );
    let context = &output_cardinality[..output_cardinality.len() - 1];
    assert!(
        input_cardinality.len() == context.len() + 1,
        "GroupByNode input {input_cardinality:?} is not one axis past its context {context:?}"
    );
    assert!(
        same_cardinality(&input_cardinality[..input_cardinality.len() - 1], context),
        "GroupByNode input {input_cardinality:?} is not one axis past its context {context:?}"
    );
    assert!(
        !is_optional_from(input_type, context.len()),
        "GroupByNode input is an optional list or has optional elements"
    );
    let groups = output_cardinality.last().expect("output is not empty");
    assert!(!groups.optional, "GroupByNode groups list is optional");
    assert!(
        !has_alignment(input_cardinality, &groups.alignment),
        "GroupByNode output {output_cardinality:?} does not mint a fresh alignment \
         for its groups (input {input_cardinality:?})"
    );
    // Each output row is `{key, value}`: the group's key struct, and its
    // rows with input fields only, in input order.
    let Element::Struct(input_struct) = &input_type.element else {
        panic!("GroupByNode input is not a struct");
    };
    let Element::Struct(output_struct) = &output_type.element else {
        panic!("GroupByNode output is not a struct");
    };
    let output_names: Vec<&str> = output_struct
        .fields
        .iter()
        .map(|f| f.name.as_str())
        .collect();
    assert!(
        output_names == ["key", "value"],
        "GroupByNode output fields {output_names:?} are not [\"key\", \"value\"]"
    );
    assert!(
        same_type(
            &output_struct.get_field("key").ty,
            &NqlType::new(key_type.element.clone(), Vec::new(), false)
        ),
        "GroupByNode output key is not its key's element"
    );
    let value_type = &output_struct.get_field("value").ty;
    let value_struct = match &value_type.element {
        Element::Struct(s) if value_type.cardinality.len() == 1 => s,
        _ => panic!("GroupByNode output value is not a list of structs"),
    };
    let input_value_struct = StructType {
        fields: input_struct
            .fields
            .iter()
            .filter(|f| value_struct.has_field(&f.name))
            .cloned()
            .collect(),
    };
    assert!(
        same_element(
            &Element::Struct(value_struct.clone()),
            &Element::Struct(input_value_struct)
        ),
        "GroupByNode output value has fields its input does not, or in another order"
    );
    // The node mints fresh alignments for its groups and its values.
    let value_alignment = &value_type.cardinality[0].alignment;
    assert!(
        !has_alignment(output_cardinality, value_alignment)
            && !has_alignment(input_cardinality, value_alignment),
        "GroupByNode output value {:?} does not mint a fresh alignment \
         (input {input_cardinality:?}, output {output_cardinality:?})",
        value_type.cardinality
    );
    assert!(
        groups.alignment.minted_as() == Some(Minted::Groups),
        "GroupByNode groups are not minted as groups"
    );
    assert!(
        value_alignment.minted_as() == Some(Minted::Value),
        "GroupByNode value is not minted as a value"
    );
}

fn check_flatten(plan: &Plan, output_type: &NqlType, input: NodeId) {
    let input_type = plan.ty(input);
    // The element type is kept, and whether it may be null.
    assert!(
        same_element(&output_type.element, &input_type.element),
        "FlattenNode output element {:?} differs from input element {:?}",
        output_type.element,
        input_type.element
    );
    assert!(
        output_type.optional == input_type.optional,
        "FlattenNode output element optional differs from its input's"
    );
    // The input extends K by at least two axes.
    assert!(
        !output_type.cardinality.is_empty(),
        "FlattenNode output has empty cardinality"
    );
    let context = &output_type.cardinality[..output_type.cardinality.len() - 1];
    assert!(
        input_type.cardinality.len() >= context.len() + 2
            && same_cardinality(prefix(&input_type.cardinality, context.len()), context),
        "FlattenNode input {:?} does not have two axes past its context {context:?}",
        input_type.cardinality
    );
    // The list at K is present (inner lists past it may be null), and so is
    // the concatenated list.
    assert!(
        !is_optional_at(input_type, context.len()),
        "FlattenNode input is an optional list"
    );
    let concatenated = output_type.cardinality.last().expect("output is not empty");
    assert!(
        !concatenated.optional,
        "FlattenNode output list is optional"
    );
    // The concatenated list has a fresh alignment.
    assert!(
        !has_alignment(&input_type.cardinality, &concatenated.alignment),
        "FlattenNode output {:?} does not mint a fresh alignment (input {:?})",
        output_type.cardinality,
        input_type.cardinality
    );
    assert!(
        concatenated.alignment.minted_as() == Some(Minted::Rows),
        "FlattenNode output is not minted as rows"
    );
}

fn check_binary_expr(
    plan: &Plan,
    output_type: &NqlType,
    signature: &OpSignature<BinaryOp>,
    left: NodeId,
    right: NodeId,
) {
    // The signature is one of the operator's, takes the operands' elements
    // and types the output.
    let operator = &signature.op;
    assert!(
        signature.index < operator.signatures.len(),
        "BinaryExprNode signature {} is not one of {}'s",
        signature.index,
        operator.name
    );
    let chosen = signature.signature();
    let operand_elements = [&plan.ty(left).element, &plan.ty(right).element];
    assert!(
        takes(&chosen.parameters, &operand_elements),
        "BinaryExprNode signature {:?} does not take its operands {operand_elements:?}",
        chosen.parameters
    );
    assert!(
        output_type.element.is_primitive(&chosen.result),
        "BinaryExprNode output element is not its signature's result"
    );
    // The operands and the output share their axes, and the output is
    // optional where an operand is.
    let left_cardinality = &plan.ty(left).cardinality;
    let right_cardinality = &plan.ty(right).cardinality;
    let output_cardinality = &output_type.cardinality;
    assert!(
        same_cardinality(left_cardinality, right_cardinality)
            && same_cardinality(right_cardinality, output_cardinality),
        "BinaryExprNode left {left_cardinality:?}, right {right_cardinality:?} \
         and output {output_cardinality:?} differ"
    );
    let either_optional = plan.ty(left).optional || plan.ty(right).optional;
    assert!(
        output_type.optional == either_optional,
        "BinaryExprNode output is not optional exactly where an operand is"
    );
}

fn check_unary_expr(
    plan: &Plan,
    output_type: &NqlType,
    signature: &OpSignature<UnaryOp>,
    operand: NodeId,
) {
    // The signature is one of the operator's, takes the operand's element
    // and types the output.
    let operator = &signature.op;
    assert!(
        signature.index < operator.signatures.len(),
        "UnaryExprNode signature {} is not one of {}'s",
        signature.index,
        operator.name
    );
    let chosen = signature.signature();
    let operand_elements = [&plan.ty(operand).element];
    assert!(
        takes(&chosen.parameters, &operand_elements),
        "UnaryExprNode signature {:?} does not take its operand {operand_elements:?}",
        chosen.parameters
    );
    assert!(
        output_type.element.is_primitive(&chosen.result),
        "UnaryExprNode output element is not its signature's result"
    );
    // The output keeps the operand's axes and whether it is optional.
    let operand_cardinality = &plan.ty(operand).cardinality;
    let output_cardinality = &output_type.cardinality;
    assert!(
        same_cardinality(operand_cardinality, output_cardinality),
        "UnaryExprNode operand {operand_cardinality:?} differs from output {output_cardinality:?}"
    );
    assert!(
        output_type.optional == plan.ty(operand).optional,
        "UnaryExprNode output element optional differs from its operand's"
    );
}

fn check_aggregate(
    plan: &Plan,
    output_type: &NqlType,
    signature: &AggregateSignature,
    operand: NodeId,
) {
    let operand_type = plan.ty(operand);
    let operand_cardinality = &operand_type.cardinality;
    // The operand has a list past `K` to fold, which is not optional.
    let depth = aggregate_context_depth(&output_type.cardinality, operand_cardinality);
    assert!(
        depth < operand_cardinality.len(),
        "AggregateNode output {:?} leaves nothing of operand {operand_cardinality:?} to fold",
        output_type.cardinality
    );
    assert!(
        !is_optional_at(operand_type, depth),
        "AggregateNode folds an optional list"
    );

    // The signature is for the folded list's elements, and its result is the
    // output per row of `K` apart from alignments. Whether it is the right
    // signature for them is its aggregate's typing (`signature_for`), not
    // re-checked.
    let element = relative_field_type(operand_type, &operand_cardinality[..depth + 1]);
    assert!(
        same_type_with(&signature.element, &element, false, true),
        "AggregateNode signature is for {:?}, but the folded list's elements are {element:?}",
        signature.element
    );
    let result = &signature.result;
    let output_per_row = relative_field_type(output_type, &output_type.cardinality[..depth]);
    assert!(
        same_type_with(&output_per_row, result, false, true),
        "AggregateNode output {output_type:?} is not its signature's result: {result:?}"
    );

    // What is inside each first list of the result keeps its alignments.
    let before = first_lists(result);
    let after = first_lists(&output_per_row);
    assert!(
        before.len() == after.len(),
        "AggregateNode result has first lists the output does not"
    );
    for (old, new) in before.iter().zip(&after) {
        assert!(
            same_type(
                &relative_field_type(new, &new.cardinality[..1]),
                &relative_field_type(old, &old.cardinality[..1]),
            ),
            "AggregateNode changes an alignment inside a first list"
        );
    }

    // Each first list has an alignment minted here, as picked.
    let old_alignments: Vec<_> = before.iter().map(|t| &t.cardinality[0].alignment).collect();
    let new_alignments: Vec<_> = after.iter().map(|t| &t.cardinality[0].alignment).collect();
    let operand_alignments = alignments_of(operand_type);
    for alignment in &new_alignments {
        assert!(
            !operand_alignments
                .iter()
                .any(|other| same_alignment(alignment, other)),
            "AggregateNode does not mint a fresh alignment"
        );
        assert!(
            alignment.minted_as() == Some(Minted::Picked),
            "AggregateNode list is not minted as picked"
        );
    }

    // Every other alignment of the output is the operand's.
    for alignment in alignments_of(&output_per_row) {
        if new_alignments
            .iter()
            .any(|new| same_alignment(&alignment, new))
        {
            continue;
        }
        assert!(
            operand_alignments
                .iter()
                .any(|other| same_alignment(&alignment, other)),
            "AggregateNode output has an alignment that is neither its operand's \
             nor minted here"
        );
    }

    // Two first lists share one exactly where they shared one.
    for index in 0..before.len() {
        for other in index + 1..before.len() {
            let shared = same_alignment(old_alignments[index], old_alignments[other]);
            let share = same_alignment(new_alignments[index], new_alignments[other]);
            assert!(
                share == shared,
                "AggregateNode first lists do not share alignments as the result's do"
            );
        }
    }
}

fn check_cast(
    plan: &Plan,
    output_type: &NqlType,
    operand: NodeId,
    conversion: &Conversion,
    cast_if: bool,
) {
    let operand_type = plan.ty(operand);
    assert!(!cast_if, "CastNode cast_if comes with explicit casts");
    // The conversion takes the operand's element and gives the output's.
    assert!(
        operand_type.element.is_primitive(&conversion.source),
        "CastNode conversion from {} does not take its operand",
        conversion.source.name()
    );
    assert!(
        output_type.element.is_primitive(&conversion.target),
        "CastNode conversion to {} does not give its output",
        conversion.target.name()
    );
    // The output keeps the operand's axes.
    assert!(
        same_cardinality(&output_type.cardinality, &operand_type.cardinality),
        "CastNode output {:?} differs from operand {:?}",
        output_type.cardinality,
        operand_type.cardinality
    );
    // The output is optional exactly where the operand is.
    assert!(
        output_type.optional == operand_type.optional,
        "CastNode output is not optional exactly where its operand is"
    );
}

fn check_coalesce(plan: &Plan, output_type: &NqlType, value: NodeId, fallback: NodeId) {
    let value_type = plan.ty(value);
    let fallback_type = plan.ty(fallback);
    let cardinality = &output_type.cardinality;
    assert!(value_type.optional, "CoalesceNode value is not optional");
    assert!(
        same_cardinality(&value_type.cardinality, cardinality)
            && same_cardinality(&fallback_type.cardinality, cardinality),
        "CoalesceNode value, fallback and output differ in cardinality"
    );
    assert!(
        output_type.optional == fallback_type.optional,
        "CoalesceNode output element optional differs from its fallback's"
    );
    // The output element is each side's.
    for side in [&value_type.element, &fallback_type.element] {
        assert!(
            same_element(&output_type.element, side),
            "CoalesceNode output element differs from its value's and fallback's"
        );
    }
}

fn check_has_value(plan: &Plan, output_type: &NqlType, operand: NodeId) {
    let operand_type = plan.ty(operand);
    let depth = output_type.cardinality.len();
    assert!(
        is_optional_at(operand_type, depth),
        "HasValueNode operand is not optional"
    );
    assert!(
        same_cardinality_with(
            &output_type.cardinality,
            prefix(&operand_type.cardinality, depth),
            true,
            true
        ),
        "HasValueNode output is not at the operand's enclosing context"
    );
    assert!(
        output_type.element.is_primitive(&PrimitiveType::bool()),
        "HasValueNode output is not bool"
    );
    assert!(!output_type.optional, "HasValueNode output is optional");
}

fn check_assert_present(plan: &Plan, output_type: &NqlType, operand: NodeId, depth: usize) {
    let operand_type = plan.ty(operand);
    assert!(
        depth <= operand_type.cardinality.len(),
        "AssertPresentNode depth {depth} is past its operand's cardinality"
    );
    assert!(
        is_optional_at(operand_type, depth),
        "AssertPresentNode operand is not optional"
    );
    assert!(
        same_type(output_type, &present_at(operand_type, depth)),
        "AssertPresentNode output is not its operand made present"
    );
}
