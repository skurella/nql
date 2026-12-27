//! The LQP: nodes in a vector, and the checks each node makes on
//! construction (docs/implementation/lqp.md). Port of `planner/lqp/__init__.py`.

use std::collections::HashMap;
use std::sync::Arc;

use crate::package::{LinkDef, Request};
use crate::plan::catalog::Conversion;
use crate::plan::dynamic::DynamicNode;
use crate::plan::functions::{AggregateSignature, ScalarSignature};
use crate::plan::lookup::Lookup;
use crate::plan::ops::{check_apply, Operation};
use crate::plan::slots::slots;
use crate::types::alignments::{alignments_of, first_lists, with_fresh_first_lists};
use crate::types::cardinality::{
    has_alignment, prefix, same_alignment, same_axis, same_cardinality, same_cardinality_with,
    suffix, Axis, Minted,
};
use crate::types::decimal::Decimal;
use crate::types::element::{Kind, StructType};
use crate::types::ty::{
    cardinality_of, common_type, effective_field_type, element_kind, element_of, is_optional_at,
    list_depth, optional_at, relative_field_type, same_kind, same_kind_with, same_type,
    same_type_with, strip, struct_element, NqlType,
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
    /// One value: a literal, such as `3`, or the type a type name names, such
    /// as `int`.
    Literal { value: Value },
    /// A struct `{...}`: one struct per row of its cardinality `K`, from the
    /// values its fields have in that row. Every field starts with `K`. A
    /// struct without fields has nothing to give its rows, so it is one
    /// struct, at `K = ()`; the builder lifts it to a longer context.
    Struct { fields: Vec<(String, NodeId)> },
    /// A projection step, `input.(value)` or `input.{...}`: one value per row
    /// of the first `depth` axes of `input`, the value `value` has in that
    /// row. Where `input`'s row is null the output is null, so where `input`
    /// is optional at `depth` the output is `value`'s type made optional.
    Projection {
        input: NodeId,
        value: NodeId,
        depth: usize,
    },
    /// A list literal `[e1, e2, ...]`: per row of the enclosing context `K`,
    /// the list of its elements' values, in the written order. `depth` is the
    /// length of `K`, and every element starts with `K`. The output is at `K`,
    /// then the list's own axis, then the elements' axes past `K`. Its type
    /// past the list's axis is the elements' common type: optional wherever
    /// one of them is. The node mints a fresh alignment for every axis past
    /// `K`, those inside struct fields included.
    ListLiteral { elements: Vec<NodeId>, depth: usize },
    /// Reads one field of a complex-typed producer. Appears wherever a
    /// consumer crosses an operator boundary to destructure a complex value.
    /// Sibling refs inside a struct resolve to the bound node directly.
    FieldAccess {
        producer: NodeId,
        field_name: String,
    },
    /// Materializes a producer at the first `depth` levels of `donor`'s
    /// cardinality, followed by the producer's levels past `zip_depth`. The
    /// first `zip_depth` levels of producer and donor are paired (zipped); the
    /// producer is repeated (broadcast) over the donor's next levels, up to
    /// `depth`.
    Lift {
        producer: NodeId,
        donor: NodeId,
        zip_depth: usize,
        depth: usize,
    },
    /// Selects elements from `input` using a bool predicate, one per row of
    /// the predicate's cardinality: a prefix of the input's, whose last axis
    /// is the one filtered. Every other axis of the input is kept; the
    /// filtered axis gets a fresh alignment because the row set changes.
    Filter { input: NodeId, predicate: NodeId },
    /// Per row of the first `depth` axes of `donor`, the rows of `target`
    /// whose keys equal the donor row's: what a filter by equality over
    /// `target` lifted to `donor` gives, without lifting it. The first
    /// `zip_depth` axes of target and donor are paired, as in a `Lift`. Each
    /// `on` pair is a key of the target's rows, at the target's first
    /// `zip_depth + 1` axes, and a key of the donor's rows, at the donor's
    /// first `depth` axes. The output is at those `depth` axes, then a fresh
    /// one for the rows kept, then the target's axes past them; with
    /// `MatchRows::First`, which keeps one row, it has no axis for them.
    Match {
        target: NodeId,
        donor: NodeId,
        zip_depth: usize,
        depth: usize,
        on: Vec<(NodeId, NodeId)>,
        /// Bounds that rows of a key outside of cannot be kept by what reads
        /// the match.
        within: Option<Within>,
        rows: MatchRows,
    },
    /// All the rows of a relational link's target, the reader read whole.
    Target { link: Arc<LinkDef> },
    /// Partitions `input` rows by `key`, one key struct per row of `input`.
    /// Each output row is `{key, value}`.
    GroupBy { input: NodeId, key: NodeId },
    /// Concatenates every axis of `input` past the enclosing context `K`
    /// into one list, once per row of `K`.
    Flatten { input: NodeId },
    /// A named catalog lookup: the source is read when the plan runs, as
    /// `request` says (empty: whole).
    Scan { key: String, request: Request },
    /// The read of a link of each of `producer`'s structs. With an
    /// aggregate in `request`, one value per struct in place of its rows.
    Link {
        producer: NodeId,
        link: Arc<LinkDef>,
        request: Request,
    },
    /// A call of a scalar function, such as `left + right` or `-operand`,
    /// through the signature the builder chose: the arguments' element types
    /// are its parameters, and the output's element type is its result.
    Function {
        signature: ScalarSignature,
        arguments: Vec<NodeId>,
    },
    /// Reduces `operand` along its first axis past the aggregate's enclosing
    /// context `K`, once per row of `K`.
    Aggregate {
        signature: AggregateSignature,
        operand: NodeId,
    },
    /// `operand` with the value `depth` levels in cast to the output's type
    /// there. The output keeps the operand's axes, and its optionals above
    /// `depth`; from `depth` on each is optional as the output says. With a
    /// `conversion`, each element, at every level of the operand's lists, is
    /// converted. The value at `depth` is cast as a whole: a null where the
    /// output has no `?`, or an element that does not convert, makes it an
    /// error value, or null under `cast_if`.
    Cast {
        operand: NodeId,
        conversion: Option<Conversion>,
        cast_if: bool,
        depth: usize,
    },
    /// The elements of one list, per row, whose fields equal the row's keys.
    Lookup(Box<Lookup>),
    /// `value ?? fallback`.
    Coalesce { value: NodeId, fallback: NodeId },
    /// `has_value(operand)`.
    HasValue { operand: NodeId },
    /// A read, step, cast or listing of `dynamic` values.
    Dynamic(DynamicNode),
    /// `struct(name: T, …)`: per row of the first `depth` axes, which every
    /// argument has, the struct type of the named types.
    StructType {
        names: Vec<String>,
        arguments: Vec<NodeId>,
        depth: usize,
    },
    /// A library operation, once per row of the first `depth` axes of its
    /// arguments, on the whole values they have there.
    Apply {
        operation: Operation,
        arguments: Vec<NodeId>,
        depth: usize,
    },
    /// The input a body is evaluated on, which the node that runs the body
    /// gives it: `recurse`'s frontier.
    Placeholder,
    /// `recurse(start, step)`: per row of the first `depth` axes, the
    /// elements reached from `start` by applying `step`, breadth first, each
    /// once by `key` (the element itself without one). `step` is a body over
    /// `frontier` and `key` one over `candidates`, both placeholders, which
    /// are evaluated once per level for all rows together.
    Recurse {
        start: NodeId,
        frontier: NodeId,
        step: NodeId,
        candidates: NodeId,
        key: Option<NodeId>,
        max_depth: Option<NodeId>,
        depth: usize,
    },
}

/// Bounds on one value of the target's rows by values of the donor row. A pair
/// of rows where a comparison is certainly false, both values being there, is
/// not given; a null or an error on either side leaves the pair to what reads
/// the match.
#[derive(Clone, Debug)]
pub struct Within {
    /// The bounded value, one per target row, as a key is.
    pub target: NodeId,
    /// How it stands to each donor's value.
    pub bounds: Vec<(Compared, NodeId)>,
}

/// How a value is to stand to a bound.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Compared {
    Less,
    AtMost,
    More,
    AtLeast,
}

impl Compared {
    /// The comparison the function `name` makes of its first argument.
    pub fn of(name: &str) -> Option<Compared> {
        match name {
            "<" => Some(Compared::Less),
            "<=" => Some(Compared::AtMost),
            ">" => Some(Compared::More),
            ">=" => Some(Compared::AtLeast),
            _ => None,
        }
    }

    /// The same comparison with its sides the other way round.
    pub fn flipped(self) -> Compared {
        match self {
            Compared::Less => Compared::More,
            Compared::AtMost => Compared::AtLeast,
            Compared::More => Compared::Less,
            Compared::AtLeast => Compared::AtMost,
        }
    }

    pub fn holds(self, ordering: std::cmp::Ordering) -> bool {
        match self {
            Compared::Less => ordering.is_lt(),
            Compared::AtMost => ordering.is_le(),
            Compared::More => ordering.is_gt(),
            Compared::AtLeast => ordering.is_ge(),
        }
    }

    /// Whether it bounds the value from above.
    pub fn from_above(self) -> bool {
        matches!(self, Compared::Less | Compared::AtMost)
    }

    pub fn sign(self) -> &'static str {
        match self {
            Compared::Less => "<",
            Compared::AtMost => "<=",
            Compared::More => ">",
            Compared::AtLeast => ">=",
        }
    }
}

/// Which of the rows that match a `Match` gives, and how its keys compare.
#[derive(Clone, Debug)]
pub enum MatchRows {
    /// Every row, as a filter by `=` keeps them: a null or NaN key equals
    /// nothing, and an error value in a key is the list's where no other key
    /// of the pair of rows differs.
    All,
    /// Every row, as a link to many reads them: a null donor row gives null,
    /// an error value in a donor row's key is that row's, and a target row
    /// with none in a key matches nothing.
    Linked(Arc<LinkDef>),
    /// As `Linked`, the first row or, where there is none, what a link to one
    /// gives: null, or the error value `no 'customer' for customer_id = 7`.
    First(Arc<LinkDef>),
}

/// The nodes of a plan, in a vector. Nodes built and then not used stay in
/// the vector, unreachable from the root.
#[derive(Clone, Debug, Default)]
pub struct Plan {
    pub nodes: Vec<Node>,
    /// For a float literal, its value as written (`ast::Literal::exact`): a
    /// constant taken at a decimal type keeps every digit.
    pub(crate) written: HashMap<NodeId, Decimal>,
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

    /// Drops the nodes added after the first `len`.
    pub(crate) fn truncate(&mut self, len: usize) {
        self.nodes.truncate(len);
        self.written.retain(|node, _| node.index() < len);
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
            NodeKind::Aggregate { operand, .. } => aggregate_context_depth(
                &cardinality_of(self.ty(id)),
                &cardinality_of(self.ty(*operand)),
            ),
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

/// Whether a value is a type.
fn is_type_value(value: &Value) -> bool {
    matches!(value, Value::Type(_))
}

fn check_node(plan: &Plan, kind: &NodeKind, output_type: &NqlType) {
    match kind {
        NodeKind::Literal { value } => check_literal(output_type, value),
        NodeKind::Struct { fields } => check_struct(plan, output_type, fields),
        NodeKind::Projection {
            input,
            value,
            depth,
        } => check_projection(plan, output_type, *input, *value, *depth),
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
            depth,
        } => check_lift(plan, output_type, *producer, *donor, *zip_depth, *depth),
        NodeKind::Filter { input, predicate } => {
            check_filter(plan, output_type, *input, *predicate)
        }
        NodeKind::Match {
            target,
            donor,
            zip_depth,
            depth,
            on,
            within,
            rows,
        } => check_match(
            plan,
            output_type,
            (*target, *donor),
            (*zip_depth, *depth),
            (on, within.as_ref()),
            rows,
        ),
        NodeKind::Target { link } => check_target(output_type, link),
        NodeKind::GroupBy { input, key } => check_group_by(plan, output_type, *input, *key),
        NodeKind::Flatten { input } => check_flatten(plan, output_type, *input),
        NodeKind::Scan { .. } => {}
        NodeKind::Lookup(lookup) => {
            assert!(
                list_depth(output_type) == lookup.context + 1,
                "LookupNode gives one list per row"
            );
        }
        NodeKind::Link {
            producer,
            link,
            request,
        } => check_link(plan, output_type, *producer, link, request),
        NodeKind::Function {
            signature,
            arguments,
        } => check_function(plan, output_type, signature, arguments),
        NodeKind::Aggregate { signature, operand } => {
            check_aggregate(plan, output_type, signature, *operand)
        }
        NodeKind::Cast {
            operand,
            conversion,
            cast_if,
            depth,
        } => check_cast(
            plan,
            output_type,
            *operand,
            conversion.as_ref(),
            *cast_if,
            *depth,
        ),
        NodeKind::Coalesce { value, fallback } => {
            check_coalesce(plan, output_type, *value, *fallback)
        }
        NodeKind::HasValue { operand } => check_has_value(plan, output_type, *operand),
        NodeKind::Dynamic(node) => crate::plan::dynamic::check(plan, node, output_type),
        NodeKind::StructType {
            arguments, depth, ..
        } => {
            for argument in arguments {
                assert_eq!(list_depth(plan.ty(*argument)), *depth);
            }
            assert_eq!(list_depth(output_type), *depth);
        }
        NodeKind::Apply {
            operation,
            arguments,
            depth,
        } => check_apply(plan, output_type, operation, arguments, *depth),
        NodeKind::Placeholder | NodeKind::Recurse { .. } => {}
    }
}

fn check_literal(output_type: &NqlType, value: &Value) {
    assert!(
        !element_of(output_type).optional,
        "LiteralNode output is optional"
    );
    let has_type_type = element_kind(output_type)
        .as_primitive()
        .is_some_and(|p| p.is_type());
    assert!(
        is_type_value(value) == has_type_type,
        "LiteralNode {value:?} does not have type {:?}",
        element_kind(output_type)
    );
}

fn check_struct(plan: &Plan, output_type: &NqlType, fields: &[(String, NodeId)]) {
    let output_cardinality = cardinality_of(output_type);
    if fields.is_empty() {
        assert!(
            output_cardinality.is_empty(),
            "a struct without fields is one struct, not one per row of {output_cardinality:?}"
        );
    }
    assert!(
        !element_of(output_type).optional,
        "StructNode output struct is optional"
    );
    for (name, field) in fields {
        let field_cardinality = cardinality_of(plan.ty(*field));
        assert!(
            same_cardinality(
                prefix(&field_cardinality, output_cardinality.len()),
                &output_cardinality
            ),
            "StructNode field {name:?} at {field_cardinality:?} \
             does not start with output {output_cardinality:?}"
        );
    }
}

fn check_projection(
    plan: &Plan,
    output_type: &NqlType,
    input: NodeId,
    value: NodeId,
    depth: usize,
) {
    let input_cardinality = cardinality_of(plan.ty(input));
    let value_cardinality = cardinality_of(plan.ty(value));
    assert!(
        depth <= input_cardinality.len(),
        "ProjectionNode depth {depth} is past its input's cardinality"
    );
    let context = &input_cardinality[..depth];
    assert!(
        same_cardinality(prefix(&value_cardinality, depth), context),
        "ProjectionNode value at {value_cardinality:?} does not start with its input's \
         first {depth} axes {context:?}"
    );
    let mut expected = plan.ty(value).clone();
    if is_optional_at(plan.ty(input), depth) {
        expected = optional_at(&expected, depth);
    }
    assert!(
        same_type(output_type, &expected),
        "ProjectionNode output is not its value's type, made optional where its input is"
    );
}

fn check_list_literal(plan: &Plan, output_type: &NqlType, elements: &[NodeId], depth: usize) {
    let output_cardinality = cardinality_of(output_type);
    assert!(!elements.is_empty(), "ListLiteralNode has no elements");
    assert!(
        depth < output_cardinality.len(),
        "ListLiteralNode depth {depth} leaves no list axis in {output_cardinality:?}"
    );

    // Every element starts with `K`.
    let context = &output_cardinality[..depth];
    for element in elements {
        let element_cardinality = cardinality_of(plan.ty(*element));
        assert!(
            same_cardinality(prefix(&element_cardinality, depth), context),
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
    let output_element_type = strip(output_type, depth + 1);
    assert!(
        same_type_with(output_element_type, &common, false, true),
        "ListLiteralNode output is not its elements' common type"
    );

    // Every alignment past `K` is minted here, each for one axis.
    let mut minted = vec![output_cardinality[depth].alignment.clone()];
    minted.extend(alignments_of(output_element_type));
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

/// The type of the read of `link` from each struct of `producer_type`: the
/// link's type under `producer_type`'s list levels, with fresh alignments for
/// its own first lists. A to-one link whose key may be null is optional.
pub fn link_read_type(link: &LinkDef, producer_type: &NqlType) -> NqlType {
    let producer_struct = struct_element(producer_type);
    let mut read = with_fresh_first_lists(&link.ty, Minted::Rows);
    if !matches!(read.kind, Kind::List(_)) {
        let optional_key = link
            .on
            .iter()
            .any(|on| producer_struct.get_field(on).ty.optional);
        read.optional = read.optional || optional_key;
    }
    effective_field_type(&read, producer_type)
}

fn check_link(
    plan: &Plan,
    output_type: &NqlType,
    producer: NodeId,
    link: &LinkDef,
    request: &Request,
) {
    let producer_type = plan.ty(producer);
    let producer_cardinality = cardinality_of(producer_type);
    assert!(
        same_cardinality(
            prefix(&cardinality_of(output_type), producer_cardinality.len()),
            &producer_cardinality
        ),
        "LinkNode output does not start with its producer's cardinality"
    );
    if request.aggregate.is_none() {
        assert!(
            same_type_with(
                output_type,
                &link_read_type(link, producer_type),
                false,
                true
            ),
            "LinkNode output is not the type of link {:?}",
            link.name
        );
    }
}

fn check_field_access(plan: &Plan, output_type: &NqlType, producer: NodeId, field_name: &str) {
    let producer_type = plan.ty(producer);
    let producer_cardinality = cardinality_of(producer_type);
    let output_cardinality = cardinality_of(output_type);
    assert!(
        same_cardinality(
            prefix(&output_cardinality, producer_cardinality.len()),
            &producer_cardinality
        ),
        "FieldAccessNode output {output_cardinality:?} \
         does not start with producer {producer_cardinality:?}"
    );
    let Some(producer_struct) = element_kind(producer_type).as_struct() else {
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
    depth: usize,
) {
    let producer_cardinality = cardinality_of(plan.ty(producer));
    let donor_cardinality = cardinality_of(plan.ty(donor));
    assert!(
        depth <= donor_cardinality.len(),
        "LiftNode depth {depth} is past its donor's cardinality"
    );
    let donor_cardinality = &donor_cardinality[..depth];
    assert!(
        zip_depth < depth,
        "zip_depth {zip_depth} leaves no donor level to add to {donor_cardinality:?}"
    );
    assert!(
        same_cardinality(
            prefix(&producer_cardinality, zip_depth),
            prefix(donor_cardinality, zip_depth)
        ),
        "producer {producer_cardinality:?} and donor {donor_cardinality:?} \
         differ in their first {zip_depth} levels"
    );
    let mut expected = donor_cardinality.to_vec();
    expected.extend_from_slice(suffix(&producer_cardinality, zip_depth));
    let output_cardinality = cardinality_of(output_type);
    assert!(
        same_cardinality(&output_cardinality, &expected),
        "LiftNode output {output_cardinality:?} inconsistent with producer \
         {producer_cardinality:?}, donor {donor_cardinality:?} and zip_depth {zip_depth}"
    );
    assert!(
        element_of(output_type).optional == element_of(plan.ty(producer)).optional,
        "LiftNode output element optional differs from its producer's"
    );
}

fn check_filter(plan: &Plan, output_type: &NqlType, input: NodeId, predicate: NodeId) {
    let input_type = plan.ty(input);
    let input_cardinality = cardinality_of(input_type);
    let predicate_cardinality = cardinality_of(plan.ty(predicate));
    let output_cardinality = cardinality_of(output_type);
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
        same_cardinality(&predicate_cardinality, prefix(&input_cardinality, rows)),
        "FilterNode predicate at {predicate_cardinality:?} does not start \
         input {input_cardinality:?}"
    );
    // Every axis but the filtered one, the predicate's last, is kept.
    assert!(
        output_cardinality.len() == input_cardinality.len(),
        "FilterNode output {output_cardinality:?} does not keep the other axes \
         of input {input_cardinality:?}"
    );
    assert!(
        same_cardinality(
            prefix(&output_cardinality, rows - 1),
            prefix(&input_cardinality, rows - 1)
        ),
        "FilterNode output does not keep the axes before the filtered one"
    );
    assert!(
        same_cardinality(
            suffix(&output_cardinality, rows),
            suffix(&input_cardinality, rows)
        ),
        "FilterNode output does not keep the axes after the filtered one"
    );
    // The filtered axis gets a fresh alignment.
    assert!(
        !has_alignment(&input_cardinality, &output_cardinality[rows - 1].alignment),
        "FilterNode output {output_cardinality:?} does not mint a fresh alignment \
         for axis {} of input {input_cardinality:?}",
        rows - 1
    );
    assert!(
        element_of(output_type).optional == element_of(input_type).optional,
        "FilterNode output element optional differs from its input's"
    );
    assert!(
        output_cardinality[rows - 1].optional == input_cardinality[rows - 1].optional,
        "FilterNode output list optional differs from its input's"
    );
    assert!(
        output_cardinality[rows - 1].alignment.minted_as() == Some(Minted::Rows),
        "FilterNode output is not minted as rows"
    );
}

fn check_match(
    plan: &Plan,
    output_type: &NqlType,
    (target, donor): (NodeId, NodeId),
    (zip_depth, depth): (usize, usize),
    (on, within): (&[(NodeId, NodeId)], Option<&Within>),
    rows: &MatchRows,
) {
    let target_type = plan.ty(target);
    let target_cardinality = cardinality_of(target_type);
    let donor_cardinality = cardinality_of(plan.ty(donor));
    let output_cardinality = cardinality_of(output_type);

    // The donor has the context, the target a list past the paired axes.
    assert!(
        depth <= donor_cardinality.len(),
        "MatchNode depth {depth} is past its donor's cardinality"
    );
    assert!(zip_depth <= depth, "MatchNode zip_depth is past its depth");
    assert!(
        zip_depth < target_cardinality.len(),
        "MatchNode target has no list past its paired axes"
    );
    let context = &donor_cardinality[..depth];
    assert!(
        same_cardinality(
            prefix(&target_cardinality, zip_depth),
            prefix(context, zip_depth)
        ),
        "MatchNode target and donor differ in their first {zip_depth} levels"
    );

    // The keys: scalars of the target's rows and of the donor's.
    assert!(!on.is_empty(), "MatchNode has no keys");
    for &(target_key, donor_key) in on {
        let target_rows = cardinality_of(plan.ty(target_key));
        let donor_rows = cardinality_of(plan.ty(donor_key));
        assert!(
            same_cardinality(&target_rows, &target_cardinality[..zip_depth + 1]),
            "MatchNode target key is not one value per target row"
        );
        assert!(
            same_cardinality(&donor_rows, context),
            "MatchNode donor key is not one value per donor row"
        );
        for key in [target_key, donor_key] {
            assert!(
                element_kind(plan.ty(key)).as_primitive().is_some(),
                "MatchNode key is not a scalar"
            );
        }
    }

    // The bounded value is one per target row, each bound one per donor row.
    if let Some(within) = within {
        let target_rows = cardinality_of(plan.ty(within.target));
        assert!(
            same_cardinality(&target_rows, &target_cardinality[..zip_depth + 1]),
            "MatchNode bounded value is not one value per target row"
        );
        for &(_, bound) in &within.bounds {
            assert!(
                same_cardinality(&cardinality_of(plan.ty(bound)), context),
                "MatchNode bound is not one value per donor row"
            );
        }
    }

    // The output: the context, the rows kept, and the target's axes past them.
    assert!(
        same_cardinality(prefix(&output_cardinality, depth), context),
        "MatchNode output does not start with its context"
    );
    let after = &target_cardinality[zip_depth + 1..];
    let listed = !matches!(rows, MatchRows::First(_));
    let past = depth + usize::from(listed);
    assert!(
        same_cardinality(suffix(&output_cardinality, past), after),
        "MatchNode output does not keep the target's axes past its rows"
    );
    if listed {
        assert!(
            output_cardinality.len() > depth,
            "MatchNode output has no list of rows"
        );
        let alignment = &output_cardinality[depth].alignment;
        assert!(
            !has_alignment(&target_cardinality, alignment),
            "MatchNode does not mint a fresh alignment"
        );
        assert!(
            !has_alignment(context, alignment),
            "MatchNode does not mint a fresh alignment"
        );
        assert!(
            alignment.minted_as() == Some(Minted::Rows),
            "MatchNode output is not minted as rows"
        );
    }
    assert!(
        same_kind_with(
            element_kind(output_type),
            element_kind(target_type),
            false,
            false
        ),
        "MatchNode output element is not its target's"
    );
    if matches!(rows, MatchRows::All) {
        assert!(
            output_cardinality[depth].optional == target_cardinality[zip_depth].optional,
            "MatchNode output list optional differs from its target's"
        );
        assert!(
            element_of(output_type).optional == element_of(target_type).optional,
            "MatchNode output element optional differs from its target's"
        );
    }
}

fn check_target(output_type: &NqlType, link: &LinkDef) {
    assert!(
        !link.to.is_empty(),
        "TargetNode of a link that is not relational"
    );
    assert!(!output_type.optional, "TargetNode output is optional");
    assert!(
        list_depth(output_type) == 1,
        "TargetNode output is not a list"
    );
    assert!(
        same_kind_with(
            element_kind(output_type),
            element_kind(&link.ty),
            false,
            false
        ),
        "TargetNode output is not its link's rows"
    );
}

fn check_group_by(plan: &Plan, output_type: &NqlType, input: NodeId, key: NodeId) {
    let input_type = plan.ty(input);
    let input_cardinality = cardinality_of(input_type);
    let key_type = plan.ty(key);
    let key_cardinality = cardinality_of(key_type);
    let output_cardinality = cardinality_of(output_type);
    assert!(
        same_cardinality(&key_cardinality, &input_cardinality),
        "GroupByNode key at {key_cardinality:?} differs from input {input_cardinality:?}"
    );
    let Some((groups, context)) = output_cardinality.split_last() else {
        panic!("GroupByNode output has empty cardinality");
    };
    assert!(
        input_cardinality.len() == context.len() + 1,
        "GroupByNode input {input_cardinality:?} is not one axis past its context {context:?}"
    );
    assert!(
        same_cardinality(&input_cardinality[..context.len()], context),
        "GroupByNode input {input_cardinality:?} is not one axis past its context {context:?}"
    );
    assert!(
        !element_of(input_type).optional,
        "GroupByNode input has optional elements"
    );
    assert!(
        groups.optional == input_cardinality[context.len()].optional,
        "GroupByNode groups list is not optional exactly where its input's is"
    );
    assert!(
        !has_alignment(&input_cardinality, &groups.alignment),
        "GroupByNode output {output_cardinality:?} does not mint a fresh alignment \
         for its groups (input {input_cardinality:?})"
    );
    // Each output row is `{key, value}`: the group's key struct, and its
    // rows with input fields only, in input order.
    let Some(input_struct) = element_kind(input_type).as_struct() else {
        panic!("GroupByNode input is not a struct");
    };
    let Some(output_struct) = element_kind(output_type).as_struct() else {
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
            &NqlType::new(element_kind(key_type).clone(), false)
        ),
        "GroupByNode output key is not its key's element"
    );
    let value_type = &output_struct.get_field("value").ty;
    let value_cardinality = cardinality_of(value_type);
    let value_struct = match element_kind(value_type) {
        Kind::Struct(s) if value_cardinality.len() == 1 => s,
        _ => panic!("GroupByNode output value is not a list of structs"),
    };
    let input_value_struct = StructType::new(
        input_struct
            .fields
            .iter()
            .filter(|f| value_struct.has_field(&f.name))
            .cloned()
            .collect(),
    );
    assert!(
        same_kind(
            &Kind::Struct(value_struct.clone()),
            &Kind::Struct(input_value_struct)
        ),
        "GroupByNode output value has fields its input does not, or in another order"
    );
    // The node mints fresh alignments for its groups and its values.
    let value_alignment = &value_cardinality[0].alignment;
    assert!(
        !has_alignment(&output_cardinality, value_alignment),
        "GroupByNode output value does not mint a fresh alignment"
    );
    assert!(
        !has_alignment(&input_cardinality, value_alignment),
        "GroupByNode output value does not mint a fresh alignment"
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
    let input_cardinality = cardinality_of(input_type);
    let output_cardinality = cardinality_of(output_type);
    // The element type is kept, and whether it may be null.
    assert!(
        same_kind(element_kind(output_type), element_kind(input_type)),
        "FlattenNode output element {:?} differs from input element {:?}",
        element_kind(output_type),
        element_kind(input_type)
    );
    assert!(
        element_of(output_type).optional == element_of(input_type).optional,
        "FlattenNode output element optional differs from its input's"
    );
    // The input extends K by at least two axes.
    let Some((concatenated, context)) = output_cardinality.split_last() else {
        panic!("FlattenNode output has empty cardinality");
    };
    assert!(
        input_cardinality.len() >= context.len() + 2,
        "FlattenNode input {input_cardinality:?} does not have two axes past its \
         context {context:?}"
    );
    assert!(
        same_cardinality(prefix(&input_cardinality, context.len()), context),
        "FlattenNode input {input_cardinality:?} does not have two axes past its \
         context {context:?}"
    );
    // The concatenated list is optional exactly where the list at K is; inner
    // lists past it may be null.
    assert!(
        concatenated.optional == is_optional_at(input_type, context.len()),
        "FlattenNode output list is not optional exactly where its input's is"
    );
    // The concatenated list has a fresh alignment.
    assert!(
        !has_alignment(&input_cardinality, &concatenated.alignment),
        "FlattenNode output {output_cardinality:?} does not mint a fresh alignment \
         (input {input_cardinality:?})"
    );
    assert!(
        concatenated.alignment.minted_as() == Some(Minted::Rows),
        "FlattenNode output is not minted as rows"
    );
}

fn check_function(
    plan: &Plan,
    output_type: &NqlType,
    signature: &ScalarSignature,
    arguments: &[NodeId],
) {
    assert!(!arguments.is_empty(), "FunctionNode has no arguments");

    // The signature is one of the function's, takes the arguments' elements
    // and types the output.
    let function = &signature.function;
    if let Some(index) = signature.index {
        assert!(
            index < function.signatures.len(),
            "FunctionNode signature {index} is not one of {}'s",
            function.name
        );
    }
    let chosen = signature.signature();
    let parameters = chosen.parameter_types();
    assert!(
        parameters.len() == arguments.len(),
        "FunctionNode signature {parameters:?} does not take its arguments"
    );
    for (argument, parameter) in arguments.iter().zip(&parameters) {
        assert!(
            element_kind(plan.ty(*argument)).is_primitive(parameter),
            "FunctionNode signature {parameters:?} does not take its arguments"
        );
    }
    assert!(
        element_kind(output_type).is_primitive(&chosen.result),
        "FunctionNode output element is not its signature's result"
    );

    // The arguments and the output share their axes, and the output is
    // optional where an argument is.
    let output_cardinality = cardinality_of(output_type);
    for (index, argument) in arguments.iter().enumerate() {
        let argument_cardinality = cardinality_of(plan.ty(*argument));
        assert!(
            same_cardinality(&argument_cardinality, &output_cardinality),
            "FunctionNode argument {index} {argument_cardinality:?} differs from output \
             {output_cardinality:?}"
        );
    }
    let any_optional = arguments
        .iter()
        .any(|argument| element_of(plan.ty(*argument)).optional);
    assert!(
        element_of(output_type).optional == (any_optional || function.optional_result),
        "FunctionNode output is not optional exactly where an argument is"
    );
}

fn check_aggregate(
    plan: &Plan,
    output_type: &NqlType,
    signature: &AggregateSignature,
    operand: NodeId,
) {
    let operand_type = plan.ty(operand);
    let operand_cardinality = cardinality_of(operand_type);
    // The operand has a list past `K` to fold, which may be optional.
    let depth = aggregate_context_depth(&cardinality_of(output_type), &operand_cardinality);
    assert!(
        depth < operand_cardinality.len(),
        "AggregateNode output {:?} leaves nothing of operand {operand_cardinality:?} to fold",
        cardinality_of(output_type)
    );
    let optional_list = is_optional_at(operand_type, depth);

    // The signature is for the folded list's elements, and its result is the
    // output per row of `K` apart from alignments. Whether it is the right
    // signature for them is its aggregate's typing (`signature_for`), not
    // re-checked.
    let element = strip(operand_type, depth + 1);
    assert!(
        same_type_with(&signature.element, element, false, true),
        "AggregateNode signature is for {:?}, but the folded list's elements are {element:?}",
        signature.element
    );
    let mut result = signature.result.clone();
    let output_per_row = strip(output_type, depth);
    // Of an optional list, the output is null where the list is.
    if optional_list {
        result.optional = true;
    }
    assert!(
        same_type_with(output_per_row, &result, false, true),
        "AggregateNode output {output_type:?} is not its signature's result: {result:?}"
    );

    // What is inside each first list of the result keeps its alignments.
    let before = first_lists(&result);
    let after = first_lists(output_per_row);
    assert!(
        before.len() == after.len(),
        "AggregateNode result has first lists the output does not"
    );
    for (old, new) in before.iter().zip(&after) {
        assert!(
            same_type(strip(new, 1), strip(old, 1)),
            "AggregateNode changes an alignment inside a first list"
        );
    }

    // Each first list has an alignment minted here, as picked.
    let first_alignment = |t: &NqlType| cardinality_of(t)[0].alignment.clone();
    let old_alignments: Vec<_> = before.iter().map(first_alignment).collect();
    let new_alignments: Vec<_> = after.iter().map(first_alignment).collect();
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
    for alignment in alignments_of(output_per_row) {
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
            let shared = same_alignment(&old_alignments[index], &old_alignments[other]);
            let share = same_alignment(&new_alignments[index], &new_alignments[other]);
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
    conversion: Option<&Conversion>,
    cast_if: bool,
    depth: usize,
) {
    let operand_type = plan.ty(operand);
    let operand_cardinality = cardinality_of(operand_type);

    // `depth` is a level of the operand.
    assert!(
        depth <= operand_cardinality.len(),
        "CastNode depth {depth} is past its operand's cardinality"
    );

    // The output keeps the operand's axes.
    let output_cardinality = cardinality_of(output_type);
    assert!(
        same_cardinality_with(&output_cardinality, &operand_cardinality, true, false),
        "CastNode output {output_cardinality:?} differs from operand {operand_cardinality:?}"
    );

    // The output is optional where the operand is above `depth`; from `depth`
    // on it is optional as the target says.
    for level in 0..depth {
        assert!(
            is_optional_at(output_type, level) == is_optional_at(operand_type, level),
            "CastNode output is not optional exactly where its operand is, at level {level}"
        );
    }

    // `cast_if` gives null where the value does not cast.
    if cast_if {
        assert!(
            strip(output_type, depth).optional,
            "CastNode with cast_if is not optional at its depth"
        );
    }

    // The conversion takes the operand's element and gives the output's;
    // without one the element is kept.
    match conversion {
        Some(conversion) => {
            assert!(
                element_kind(operand_type).is_primitive(&conversion.source),
                "CastNode conversion from {} does not take its operand",
                conversion.source.name()
            );
            assert!(
                element_kind(output_type).is_primitive(&conversion.target),
                "CastNode conversion to {} does not give its output",
                conversion.target.name()
            );
        }
        // Without a conversion the element is kept, or is a struct whose
        // fields are converted to a common type's.
        None => {
            let (output, operand) = (element_kind(output_type), element_kind(operand_type));
            let names = |kind: &Kind| -> Option<Vec<String>> {
                let fields = &kind.as_struct()?.fields;
                Some(fields.iter().map(|f| f.name.clone()).collect())
            };
            let structs = names(output).is_some() && names(output) == names(operand);
            if !structs {
                assert!(
                    same_kind(output, operand),
                    "CastNode without a conversion changes its operand's element"
                );
            }
        }
    }
}

fn check_coalesce(plan: &Plan, output_type: &NqlType, value: NodeId, fallback: NodeId) {
    let value_type = plan.ty(value);
    let fallback_type = plan.ty(fallback);
    let cardinality = cardinality_of(output_type);
    assert!(
        element_of(value_type).optional,
        "CoalesceNode value is not optional"
    );
    assert!(
        same_cardinality(&cardinality_of(value_type), &cardinality),
        "CoalesceNode value, fallback and output differ in cardinality"
    );
    assert!(
        same_cardinality(&cardinality_of(fallback_type), &cardinality),
        "CoalesceNode value, fallback and output differ in cardinality"
    );
    assert!(
        element_of(output_type).optional == element_of(fallback_type).optional,
        "CoalesceNode output element optional differs from its fallback's"
    );
    // The output element is each side's.
    let element = element_kind(output_type);
    for side in [element_kind(value_type), element_kind(fallback_type)] {
        assert!(
            same_kind(element, side),
            "CoalesceNode output element differs from its value's and fallback's"
        );
    }
}

fn check_has_value(plan: &Plan, output_type: &NqlType, operand: NodeId) {
    let operand_type = plan.ty(operand);
    let depth = list_depth(output_type);
    assert!(
        is_optional_at(operand_type, depth),
        "HasValueNode operand is not optional"
    );
    assert!(
        same_cardinality(
            &cardinality_of(output_type),
            prefix(&cardinality_of(operand_type), depth)
        ),
        "HasValueNode output is not at the operand's enclosing context"
    );
    assert!(
        element_kind(output_type)
            .as_primitive()
            .is_some_and(|p| p.is_bool()),
        "HasValueNode output is not bool"
    );
    assert!(
        !element_of(output_type).optional,
        "HasValueNode output is optional"
    );
}
