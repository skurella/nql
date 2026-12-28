//! The LQP: nodes in a vector, and the checks each node makes on construction
//! (docs/implementation/lqp.md). A broken node is an internal bug and panics.

use crate::plan::catalog::Conversion;
use crate::plan::functions::{AggregateSignature, ScalarSignature};
use crate::plan::slots::slots;
use crate::types::alignment::{Alignment, Minted, Origin};
use crate::types::cardinality::{Axis, has_alignment};
use crate::types::nql_type::{
    ElementKind, FieldDef, Kind, NqlType, PrimitiveType, StructType, common_type,
    effective_field_type, relative_field_type,
};
use crate::types::value::Scalar;

/// The position of a node in its [`Plan`]. A node's children are added before
/// it, so id order is a topological order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId(pub u32);

impl NodeId {
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

/// One node of a plan: what it computes, and its type.
#[derive(Clone, Debug)]
pub struct Node {
    pub kind: NodeKind,
    pub output_type: NqlType,
}

/// What a node computes, one variant per node class. Edges are [`NodeId`]s.
#[derive(Clone, Debug)]
pub enum NodeKind {
    /// One value: a literal, such as `3`, or the type a type name names, such
    /// as `int`.
    Literal { value: Scalar },
    /// A struct `{...}`: one struct per row of its cardinality K, from the
    /// values its fields have in that row. Built for a struct literal, the
    /// struct of a struct projection and a function argument's struct. Every
    /// field starts with K. A struct without fields has nothing to give its
    /// rows, so it is one struct, at `K = ()`
    /// ([`NodeKind::empty_struct`]); the builder lifts it to a longer context,
    /// as it lifts a literal.
    Struct { fields: Vec<(String, NodeId)> },
    /// A projection step, `input.(value)` or `input.{...}`: one value per row
    /// of the first `depth` axes of `input`, the value `value` has in that row.
    /// `value` is built once per row of those axes, the enclosing context K of
    /// its body, so its cardinality starts with K, and the output is `value`'s
    /// type. For `x.{...}`, `value` is the struct's node. `input` has more axes
    /// than `depth` when the step's elements are themselves lists. Where
    /// `input`'s row is null the output is null, so where `input` is optional
    /// at `depth` the output is `value`'s type made optional.
    Projection {
        input: NodeId,
        value: NodeId,
        depth: usize,
    },
    /// A list literal `[e1, e2, ...]`: per row of the enclosing context K, the
    /// list of its elements' values, in the written order. `depth` is the
    /// length of K, and every element starts with K. The output is at K, then
    /// the list's own axis, then the elements' axes past K. Its type past the
    /// list's axis is the elements' common type. The node mints a fresh
    /// alignment for every axis past K, those inside struct fields included.
    ListLiteral { elements: Vec<NodeId>, depth: usize },
    /// Reads one field of a complex-typed producer. Appears wherever a consumer
    /// crosses an operator boundary to destructure a complex value. Sibling
    /// refs inside a struct resolve to the bound node directly.
    FieldAccess {
        producer: NodeId,
        field_name: String,
    },
    /// Materializes a producer at the first `depth` levels of `donor`'s
    /// cardinality, followed by the producer's levels past `zip_depth`. The
    /// first `zip_depth` levels of producer and donor are paired (zipped); the
    /// producer is repeated (broadcast) over the donor's next levels, up to
    /// `depth`. The executor reads only the donor value's lengths.
    Lift {
        producer: NodeId,
        donor: NodeId,
        zip_depth: usize,
        depth: usize,
    },
    /// Selects elements from `input` using a bool predicate, one per row of the
    /// predicate's cardinality: a prefix of the input's, whose last axis is the
    /// one filtered. Every other axis of the input is kept; the filtered axis
    /// gets a fresh alignment because the row set changes.
    Filter { input: NodeId, predicate: NodeId },
    /// Partitions `input` rows by `key`, one key struct per row of `input`.
    /// Each output row is `{key, value}`: the group's key struct, and `value`,
    /// a nested table of the group's rows, with the input fields its type
    /// lists. The groups are formed once per row of the enclosing context K,
    /// from the rows on `input`'s one axis past K.
    GroupBy { input: NodeId, key: NodeId },
    /// Concatenates every axis of `input` past the enclosing context K into one
    /// list, once per row of K.
    Flatten { input: NodeId },
    /// A named catalog lookup; the value is resolved at execution time.
    Scan { key: String },
    /// A call of a scalar function, such as `left + right` or `-operand`,
    /// through the signature the builder chose.
    Function {
        signature: ScalarSignature,
        arguments: Vec<NodeId>,
    },
    /// Reduces `operand` along its first axis past the aggregate's enclosing
    /// context K, once per row of K ([`Plan::context_depth`]). The result's
    /// first lists leave the rows of the folded list they were in, so the node
    /// mints a fresh alignment for each.
    Aggregate {
        signature: AggregateSignature,
        operand: NodeId,
    },
    /// Each element of `operand`, at every level of its lists, converted by
    /// `conversion`. `cast_if`, a cast that gives null instead of an error
    /// value, comes with explicit casts.
    Cast {
        operand: NodeId,
        conversion: Conversion,
        cast_if: bool,
    },
    /// `value ?? fallback`: per value at the outermost optional level of
    /// `value` going inward from the enclosing context K, `value` where it is
    /// present, otherwise `fallback`.
    Coalesce { value: NodeId, fallback: NodeId },
    /// `has_value(operand)`: per value at the outermost optional level of
    /// `operand` going inward from the enclosing context K, whether it is
    /// present.
    HasValue { operand: NodeId },
    /// `operand!`: `operand` with its value `depth` levels in present; null
    /// there is an execution error.
    AssertPresent { operand: NodeId, depth: usize },
}

impl NodeKind {
    /// The struct `{}`, with its type.
    pub fn empty_struct() -> (NodeKind, NqlType) {
        let output_type = NqlType {
            kind: Kind::Struct(StructType { fields: Vec::new() }),
            optional: false,
        };
        (NodeKind::Struct { fields: Vec::new() }, output_type)
    }
}

/// The nodes of a plan, in a vector. Nodes built and then not used stay in the
/// vector, unreachable from the root.
#[derive(Clone, Debug, Default)]
pub struct Plan {
    nodes: Vec<Node>,
}

impl Plan {
    pub fn new() -> Plan {
        Plan::default()
    }

    /// How many nodes were added.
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
        &self.node(id).kind
    }

    pub fn output_type(&self, id: NodeId) -> &NqlType {
        &self.node(id).output_type
    }

    /// Adds a node, after running the checks of its class (Python's
    /// `__post_init__`).
    pub fn add(&mut self, kind: NodeKind, output_type: NqlType) -> NodeId {
        for slot in slots(&kind) {
            assert!(
                slot.child.index() < self.nodes.len(),
                "a node reads {:?}, which is not in the plan",
                slot.child
            );
        }
        self.check(&kind, &output_type);
        let id = NodeId(u32::try_from(self.nodes.len()).expect("plan has too many nodes"));
        self.nodes.push(Node { kind, output_type });
        id
    }

    /// The length of the enclosing context K of the aggregate node `id`: its
    /// output's and its operand's cardinalities agree up to there. Past it the
    /// operand has the folded axis, and the output the result's own axes, if
    /// any, whose first is fresh.
    pub fn context_depth(&self, id: NodeId) -> usize {
        match self.kind(id) {
            NodeKind::Aggregate { operand, .. } => {
                agreeing_depth(self.output_type(id), self.output_type(*operand))
            }
            other => panic!("context_depth of a node that is not an aggregate: {other:?}"),
        }
    }

    fn check(&self, kind: &NodeKind, output_type: &NqlType) {
        match kind {
            NodeKind::Literal { value } => check_literal(output_type, value),
            NodeKind::Struct { fields } => self.check_struct(output_type, fields),
            NodeKind::Projection {
                input,
                value,
                depth,
            } => self.check_projection(output_type, *input, *value, *depth),
            NodeKind::ListLiteral { elements, depth } => {
                self.check_list_literal(output_type, elements, *depth)
            }
            NodeKind::FieldAccess {
                producer,
                field_name,
            } => self.check_field_access(output_type, *producer, field_name),
            NodeKind::Lift {
                producer,
                donor,
                zip_depth,
                depth,
            } => self.check_lift(output_type, *producer, *donor, *zip_depth, *depth),
            NodeKind::Filter { input, predicate } => {
                self.check_filter(output_type, *input, *predicate)
            }
            NodeKind::GroupBy { input, key } => self.check_group_by(output_type, *input, *key),
            NodeKind::Flatten { input } => self.check_flatten(output_type, *input),
            NodeKind::Scan { .. } => {}
            NodeKind::Function {
                signature,
                arguments,
            } => self.check_function(output_type, signature, arguments),
            NodeKind::Aggregate { signature, operand } => {
                self.check_aggregate(output_type, signature, *operand)
            }
            NodeKind::Cast {
                operand,
                conversion,
                cast_if,
            } => self.check_cast(output_type, *operand, conversion, *cast_if),
            NodeKind::Coalesce { value, fallback } => {
                self.check_coalesce(output_type, *value, *fallback)
            }
            NodeKind::HasValue { operand } => self.check_has_value(output_type, *operand),
            NodeKind::AssertPresent { operand, depth } => {
                self.check_assert_present(output_type, *operand, *depth)
            }
        }
    }

    fn check_struct(&self, output_type: &NqlType, fields: &[(String, NodeId)]) {
        let output_cardinality = output_type.cardinality();
        if fields.is_empty() {
            assert!(
                output_cardinality.is_empty(),
                "a struct without fields is one struct, not one per row of {output_cardinality:?}"
            );
        }
        assert!(
            !output_type.element().optional,
            "StructNode output struct is optional"
        );
        for (name, field) in fields {
            let field_cardinality = self.output_type(*field).cardinality();
            assert!(
                field_cardinality.starts_with(&output_cardinality),
                "StructNode field '{name}' at {field_cardinality:?} \
                 does not start with output {output_cardinality:?}"
            );
        }
    }

    fn check_projection(&self, output_type: &NqlType, input: NodeId, value: NodeId, depth: usize) {
        let input_type = self.output_type(input);
        let value_type = self.output_type(value);
        assert!(
            depth <= input_type.depth(),
            "ProjectionNode depth {depth} is past its input's cardinality"
        );
        let input_cardinality = input_type.cardinality();
        let value_cardinality = value_type.cardinality();
        let context = &input_cardinality[..depth];
        assert!(
            value_cardinality.starts_with(context),
            "ProjectionNode value at {value_cardinality:?} does not start with its input's \
             first {depth} axes {context:?}"
        );
        let expected = if input_type.is_optional_at(depth) {
            value_type.optional_at(depth)
        } else {
            value_type.clone()
        };
        assert!(
            *output_type == expected,
            "ProjectionNode output is not its value's type, made optional where its input is"
        );
    }

    fn check_list_literal(&self, output_type: &NqlType, elements: &[NodeId], depth: usize) {
        let output_cardinality = output_type.cardinality();
        assert!(!elements.is_empty(), "ListLiteralNode has no elements");
        assert!(
            depth < output_cardinality.len(),
            "ListLiteralNode depth {depth} leaves no list axis in {output_cardinality:?}"
        );

        // Every element starts with `K`.
        let context = &output_cardinality[..depth];
        for element in elements {
            let element_cardinality = self.output_type(*element).cardinality();
            assert!(
                element_cardinality.starts_with(context),
                "ListLiteralNode element at {element_cardinality:?} \
                 does not start with its context {context:?}"
            );
        }
        let element_types: Vec<NqlType> = elements
            .iter()
            .map(|element| relative_field_type(self.output_type(*element), context))
            .collect();
        let element_types: Vec<&NqlType> = element_types.iter().collect();
        let common = common_type(&element_types, Minted::Literal)
            .expect("ListLiteralNode elements have no common type");

        // The list itself is present, and holds the elements' common type.
        assert!(
            !output_cardinality[depth].optional,
            "ListLiteralNode list is optional"
        );
        let output_element_type = output_type.strip(depth + 1);
        assert!(
            output_element_type.same_apart_from_alignments(&common),
            "ListLiteralNode output is not its elements' common type"
        );

        // Every alignment past `K` is minted here, each for one axis.
        let mut minted = vec![output_cardinality[depth].alignment.clone()];
        minted.extend(output_element_type.alignments());
        for (index, alignment) in minted.iter().enumerate() {
            assert!(
                !minted[index + 1..].contains(alignment),
                "ListLiteralNode mints one alignment for two axes"
            );
            assert!(
                minted_as(alignment, Minted::Literal),
                "ListLiteralNode axis is not minted as literal"
            );
            for element in elements {
                let element_alignments = self.output_type(*element).alignments();
                assert!(
                    !element_alignments.contains(alignment),
                    "ListLiteralNode does not mint a fresh alignment"
                );
            }
        }
    }

    fn check_field_access(&self, output_type: &NqlType, producer: NodeId, field_name: &str) {
        let producer_type = self.output_type(producer);
        let producer_cardinality = producer_type.cardinality();
        let output_cardinality = output_type.cardinality();
        assert!(
            output_cardinality.starts_with(&producer_cardinality),
            "FieldAccessNode output {output_cardinality:?} \
             does not start with producer {producer_cardinality:?}"
        );
        let ElementKind::Struct(producer_struct) = producer_type.element_kind() else {
            panic!("FieldAccessNode producer is not a struct");
        };
        let field = field_of(producer_struct, field_name);
        assert!(
            *output_type == effective_field_type(&field.field_type, producer_type),
            "FieldAccessNode output is not the effective type of field '{field_name}'"
        );
    }

    fn check_lift(
        &self,
        output_type: &NqlType,
        producer: NodeId,
        donor: NodeId,
        zip_depth: usize,
        depth: usize,
    ) {
        let producer_type = self.output_type(producer);
        let donor_type = self.output_type(donor);
        assert!(
            depth <= donor_type.depth(),
            "LiftNode depth {depth} is past its donor's cardinality"
        );
        let producer_cardinality = producer_type.cardinality();
        let donor_cardinality = donor_type.cardinality()[..depth].to_vec();
        assert!(
            zip_depth < depth,
            "zip_depth {zip_depth} leaves no donor level to add to {donor_cardinality:?}"
        );
        assert!(
            producer_cardinality.starts_with(&donor_cardinality[..zip_depth]),
            "producer {producer_cardinality:?} and donor {donor_cardinality:?} \
             differ in their first {zip_depth} levels"
        );
        let mut expected = donor_cardinality.clone();
        expected.extend_from_slice(&producer_cardinality[zip_depth..]);
        assert!(
            output_type.cardinality() == expected,
            "LiftNode output {:?} inconsistent with producer {producer_cardinality:?}, \
             donor {donor_cardinality:?} and zip_depth {zip_depth}",
            output_type.cardinality()
        );
        assert!(
            output_type.element().optional == producer_type.element().optional,
            "LiftNode output element optional differs from its producer's"
        );
    }

    fn check_filter(&self, output_type: &NqlType, input: NodeId, predicate: NodeId) {
        let input_type = self.output_type(input);
        let predicate_type = self.output_type(predicate);
        let input_cardinality = input_type.cardinality();
        let predicate_cardinality = predicate_type.cardinality();
        let output_cardinality = output_type.cardinality();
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
            input_cardinality.starts_with(&predicate_cardinality),
            "FilterNode predicate at {predicate_cardinality:?} does not start \
             input {input_cardinality:?}"
        );
        // Every axis but the filtered one, the predicate's last, is kept.
        let same_length = output_cardinality.len() == input_cardinality.len();
        let kept = same_length
            && output_cardinality[..rows - 1] == input_cardinality[..rows - 1]
            && output_cardinality[rows..] == input_cardinality[rows..];
        assert!(
            kept,
            "FilterNode output {output_cardinality:?} does not keep the other axes \
             of input {input_cardinality:?}"
        );
        // The filtered axis gets a fresh alignment.
        let filtered = &output_cardinality[rows - 1];
        assert!(
            !has_alignment(&input_cardinality, &filtered.alignment),
            "FilterNode output {output_cardinality:?} does not mint a fresh alignment \
             for axis {} of input {input_cardinality:?}",
            rows - 1
        );
        assert!(
            output_type.element().optional == input_type.element().optional,
            "FilterNode output element optional differs from its input's"
        );
        assert!(
            filtered.optional == input_cardinality[rows - 1].optional,
            "FilterNode output list optional differs from its input's"
        );
        assert!(
            !predicate_type.element().optional,
            "FilterNode predicate is optional"
        );
        assert!(
            minted_as(&filtered.alignment, Minted::Rows),
            "FilterNode output is not minted as rows"
        );
    }

    fn check_group_by(&self, output_type: &NqlType, input: NodeId, key: NodeId) {
        let input_type = self.output_type(input);
        let key_type = self.output_type(key);
        let input_cardinality = input_type.cardinality();
        let key_cardinality = key_type.cardinality();
        let output_cardinality = output_type.cardinality();
        assert!(
            key_cardinality == input_cardinality,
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
            input_cardinality.starts_with(context),
            "GroupByNode input {input_cardinality:?} is not one axis past its context {context:?}"
        );
        assert!(
            !input_type.element().optional,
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
        let ElementKind::Struct(input_struct) = input_type.element_kind() else {
            panic!("GroupByNode input is not a struct");
        };
        let ElementKind::Struct(output_struct) = output_type.element_kind() else {
            panic!("GroupByNode output is not a struct");
        };
        let output_names: Vec<&str> = output_struct
            .fields
            .iter()
            .map(|f| f.name.as_str())
            .collect();
        assert!(
            output_names == ["key", "value"],
            "GroupByNode output fields {output_names:?} are not ['key', 'value']"
        );
        let key_element = NqlType {
            kind: key_type.element_kind().to_kind(),
            optional: false,
        };
        assert!(
            field_of(output_struct, "key").field_type == key_element,
            "GroupByNode output key is not its key's element"
        );
        let value_type = &field_of(output_struct, "value").field_type;
        let value_struct = match value_type.element_kind() {
            ElementKind::Struct(value_struct) if value_type.depth() == 1 => value_struct,
            _ => panic!("GroupByNode output value is not a list of structs"),
        };
        let input_value_fields = input_struct
            .fields
            .iter()
            .filter(|f| value_struct.field(&f.name).is_some());
        assert!(
            value_struct.fields.iter().eq(input_value_fields),
            "GroupByNode output value has fields its input does not, or in another order"
        );
        // The node mints fresh alignments for its groups and its values.
        let value_cardinality = value_type.cardinality();
        let value_alignment = &value_cardinality[0].alignment;
        let reused = has_alignment(&output_cardinality, value_alignment)
            || has_alignment(&input_cardinality, value_alignment);
        assert!(
            !reused,
            "GroupByNode output value {value_cardinality:?} does not mint a fresh \
             alignment (input {input_cardinality:?}, output {output_cardinality:?})"
        );
        assert!(
            minted_as(&groups.alignment, Minted::Groups),
            "GroupByNode groups are not minted as groups"
        );
        assert!(
            minted_as(value_alignment, Minted::Value),
            "GroupByNode value is not minted as a value"
        );
    }

    fn check_flatten(&self, output_type: &NqlType, input: NodeId) {
        let input_type = self.output_type(input);
        // The element type is kept, and whether it may be null.
        let (input_kind, output_kind) = (input_type.element_kind(), output_type.element_kind());
        assert!(
            output_kind == input_kind,
            "FlattenNode output element {output_kind:?} differs from input element {input_kind:?}"
        );
        assert!(
            output_type.element().optional == input_type.element().optional,
            "FlattenNode output element optional differs from its input's"
        );
        // The input extends K by at least two axes.
        let input_cardinality = input_type.cardinality();
        let output_cardinality = output_type.cardinality();
        let Some((concatenated, context)) = output_cardinality.split_last() else {
            panic!("FlattenNode output has empty cardinality");
        };
        let extends_context =
            input_cardinality.len() >= context.len() + 2 && input_cardinality.starts_with(context);
        assert!(
            extends_context,
            "FlattenNode input {input_cardinality:?} does not have two axes past its \
             context {context:?}"
        );
        // The concatenated list is optional exactly where the list at K is;
        // inner lists past it may be null.
        assert!(
            concatenated.optional == input_type.is_optional_at(context.len()),
            "FlattenNode output list is not optional exactly where its input's is"
        );
        // The concatenated list has a fresh alignment.
        assert!(
            !has_alignment(&input_cardinality, &concatenated.alignment),
            "FlattenNode output {output_cardinality:?} does not mint a fresh \
             alignment (input {input_cardinality:?})"
        );
        assert!(
            minted_as(&concatenated.alignment, Minted::Rows),
            "FlattenNode output is not minted as rows"
        );
    }

    fn check_function(
        &self,
        output_type: &NqlType,
        signature: &ScalarSignature,
        arguments: &[NodeId],
    ) {
        assert!(!arguments.is_empty(), "FunctionNode has no arguments");

        // The signature, one of the function's ([`ScalarSignature::new`]),
        // takes the arguments' elements and types the output.
        let chosen = signature.signature();
        let parameter_types = chosen.parameter_types();
        let argument_elements: Vec<ElementKind<'_>> = arguments
            .iter()
            .map(|argument| self.output_type(*argument).element_kind())
            .collect();
        let taken = parameter_types
            .iter()
            .map(|primitive| ElementKind::Primitive(primitive));
        assert!(
            taken.eq(argument_elements.iter().copied()),
            "FunctionNode signature {parameter_types:?} does not take its arguments \
             {argument_elements:?}"
        );
        assert!(
            output_type.element_kind() == ElementKind::Primitive(&chosen.result),
            "FunctionNode output element is not its signature's result"
        );

        // The arguments and the output share their axes, and the output is
        // optional where an argument is.
        let output_cardinality = output_type.cardinality();
        for (index, argument) in arguments.iter().enumerate() {
            let argument_cardinality = self.output_type(*argument).cardinality();
            assert!(
                argument_cardinality == output_cardinality,
                "FunctionNode argument {index} {argument_cardinality:?} differs from output \
                 {output_cardinality:?}"
            );
        }
        let any_optional = arguments
            .iter()
            .any(|argument| self.output_type(*argument).element().optional);
        assert!(
            output_type.element().optional == any_optional,
            "FunctionNode output is not optional exactly where an argument is"
        );
    }

    fn check_aggregate(
        &self,
        output_type: &NqlType,
        signature: &AggregateSignature,
        operand: NodeId,
    ) {
        let operand_type = self.output_type(operand);
        // The operand has a list past K to fold, which may be optional.
        let depth = agreeing_depth(output_type, operand_type);
        assert!(
            depth < operand_type.depth(),
            "AggregateNode output {:?} leaves nothing of operand {:?} to fold",
            output_type.cardinality(),
            operand_type.cardinality()
        );
        let optional_list = operand_type.is_optional_at(depth);

        // The signature is for the folded list's elements, and its result is
        // the output per row of K apart from alignments. Whether it is the
        // right signature for them is its aggregate's typing
        // (`signature_for`), not re-checked.
        let element = operand_type.strip(depth + 1);
        assert!(
            signature.element.same_apart_from_alignments(element),
            "AggregateNode signature is for {:?}, but the folded list's elements are \
             {element:?}",
            signature.element
        );
        let mut result = signature.result.clone();
        let output_per_row = output_type.strip(depth);
        // Of an optional list, the output is null where the list is.
        if optional_list {
            result.optional = true;
        }
        assert!(
            output_per_row.same_apart_from_alignments(&result),
            "AggregateNode output {output_type:?} is not its signature's result: {result:?}"
        );

        // What is inside each first list of the result keeps its alignments.
        let before = result.first_lists();
        let after = output_per_row.first_lists();
        assert!(
            before.len() == after.len(),
            "AggregateNode changes the number of first lists"
        );
        for (old, new) in before.iter().zip(&after) {
            assert!(
                new.strip(1) == old.strip(1),
                "AggregateNode changes an alignment inside a first list"
            );
        }

        // Each first list has an alignment minted here, as picked.
        let first_alignment = |list: &&NqlType| list.cardinality()[0].alignment.clone();
        let old_alignments: Vec<Alignment> = before.iter().map(first_alignment).collect();
        let new_alignments: Vec<Alignment> = after.iter().map(first_alignment).collect();
        let operand_alignments = operand_type.alignments();
        for alignment in &new_alignments {
            assert!(
                !operand_alignments.contains(alignment),
                "AggregateNode does not mint a fresh alignment"
            );
            assert!(
                minted_as(alignment, Minted::Picked),
                "AggregateNode list is not minted as picked"
            );
        }

        // Every other alignment of the output is the operand's.
        for alignment in output_per_row.alignments() {
            if new_alignments.contains(&alignment) {
                continue;
            }
            assert!(
                operand_alignments.contains(&alignment),
                "AggregateNode output has an alignment that is neither its operand's \
                 nor minted here"
            );
        }

        // Two first lists share one exactly where they shared one.
        for index in 0..old_alignments.len() {
            for other in index + 1..old_alignments.len() {
                let shared = old_alignments[index] == old_alignments[other];
                let share = new_alignments[index] == new_alignments[other];
                assert!(
                    share == shared,
                    "AggregateNode first lists do not share alignments as the result's do"
                );
            }
        }
    }

    fn check_cast(
        &self,
        output_type: &NqlType,
        operand: NodeId,
        conversion: &Conversion,
        cast_if: bool,
    ) {
        let operand_type = self.output_type(operand);
        assert!(!cast_if, "CastNode cast_if comes with explicit casts");
        // The conversion takes the operand's element and gives the output's.
        assert!(
            operand_type.element_kind() == ElementKind::Primitive(&conversion.source),
            "CastNode conversion from {} does not take its operand",
            conversion.source.name()
        );
        assert!(
            output_type.element_kind() == ElementKind::Primitive(&conversion.target),
            "CastNode conversion to {} does not give its output",
            conversion.target.name()
        );
        // The output keeps the operand's axes.
        assert!(
            output_type.cardinality() == operand_type.cardinality(),
            "CastNode output {:?} differs from operand {:?}",
            output_type.cardinality(),
            operand_type.cardinality()
        );
        // The output is optional exactly where the operand is.
        assert!(
            output_type.element().optional == operand_type.element().optional,
            "CastNode output is not optional exactly where its operand is"
        );
    }

    fn check_coalesce(&self, output_type: &NqlType, value: NodeId, fallback: NodeId) {
        let value_type = self.output_type(value);
        let fallback_type = self.output_type(fallback);
        let cardinality = output_type.cardinality();
        assert!(
            value_type.element().optional,
            "CoalesceNode value is not optional"
        );
        let cardinalities_agree =
            value_type.cardinality() == cardinality && fallback_type.cardinality() == cardinality;
        assert!(
            cardinalities_agree,
            "CoalesceNode value, fallback and output differ in cardinality"
        );
        assert!(
            output_type.element().optional == fallback_type.element().optional,
            "CoalesceNode output element optional differs from its fallback's"
        );
        // The output element is each side's.
        let element = output_type.element_kind();
        for side in [value_type.element_kind(), fallback_type.element_kind()] {
            assert!(
                element == side,
                "CoalesceNode output element differs from its value's and fallback's"
            );
        }
    }

    fn check_has_value(&self, output_type: &NqlType, operand: NodeId) {
        let operand_type = self.output_type(operand);
        let depth = output_type.depth();
        assert!(
            operand_type.is_optional_at(depth),
            "HasValueNode operand is not optional"
        );
        assert!(
            operand_type
                .cardinality()
                .starts_with(&output_type.cardinality()),
            "HasValueNode output is not at the operand's enclosing context"
        );
        assert!(
            output_type.element_kind() == ElementKind::Primitive(&PrimitiveType::Bool),
            "HasValueNode output is not bool"
        );
        assert!(
            !output_type.element().optional,
            "HasValueNode output is optional"
        );
    }

    fn check_assert_present(&self, output_type: &NqlType, operand: NodeId, depth: usize) {
        let operand_type = self.output_type(operand);
        assert!(
            depth <= operand_type.depth(),
            "AssertPresentNode depth {depth} is past its operand's cardinality"
        );
        assert!(
            operand_type.is_optional_at(depth),
            "AssertPresentNode operand is not optional"
        );
        assert!(
            *output_type == operand_type.present_at(depth),
            "AssertPresentNode output is not its operand made present"
        );
    }
}

fn check_literal(output_type: &NqlType, value: &Scalar) {
    assert!(
        !output_type.element().optional,
        "LiteralNode output is optional"
    );
    let holds_a_type = matches!(value, Scalar::Type(_));
    let has_type_type = output_type.element_kind() == ElementKind::Primitive(&PrimitiveType::Type);
    assert!(
        holds_a_type == has_type_type,
        "LiteralNode {value:?} does not have type {:?}",
        output_type.element_kind()
    );
}

/// The field `name` of `struct_type`. Panics if there is none.
fn field_of<'a>(struct_type: &'a StructType, name: &str) -> &'a FieldDef {
    let field = struct_type.field(name);
    field.unwrap_or_else(|| panic!("no field '{name}'"))
}

/// How many outer axes the two types share.
fn agreeing_depth(a: &NqlType, b: &NqlType) -> usize {
    let (a, b): (Vec<Axis>, Vec<Axis>) = (a.cardinality(), b.cardinality());
    a.iter().zip(&b).take_while(|(x, y)| x == y).count()
}

/// Whether `alignment` was minted as `minted`.
fn minted_as(alignment: &Alignment, minted: Minted) -> bool {
    *alignment.origin() == Origin::Minted(minted)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::catalog::TypeCatalog;
    use crate::plan::test_support::{
        TestAggregate, TestTypes, add_scan, add_struct, aggregate_signature, axis, bool_type,
        float_type, int_type, lists, literal, optional, optional_axis, plus, prim, struct_of,
        text_type,
    };
    use crate::types::alignment::{Alignment, Origin};
    use crate::types::value::{TypeValue, TypeValueKind};

    /// An axis of a new alignment minted as `minted`.
    fn minted(minted: Minted) -> Axis {
        Axis {
            alignment: Alignment::new(Origin::Minted(minted)),
            optional: false,
        }
    }

    /// Adds a node to a copy of `plan`.
    fn add(plan: &Plan, kind: NodeKind, output_type: NqlType) -> NodeId {
        plan.clone().add(kind, output_type)
    }

    /// The message of the check that rejects the node, which must be rejected.
    fn rejection(plan: &Plan, kind: NodeKind, output_type: NqlType) -> String {
        let mut plan = plan.clone();
        let added = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            plan.add(kind, output_type)
        }));
        let panic = added.expect_err("the node is rejected");
        match panic.downcast::<String>() {
            Ok(message) => *message,
            Err(panic) => panic.downcast::<&str>().expect("a message").to_string(),
        }
    }

    /// Checks that each node is rejected with a message holding its part.
    fn assert_rejections(plan: &Plan, cases: Vec<(NodeKind, NqlType, &str)>) {
        for (kind, output_type, expected) in cases {
            let message = rejection(plan, kind, output_type);

            assert!(message.contains(expected), "{message}\nnot: {expected}");
        }
    }

    #[test]
    fn a_node_reads_only_nodes_of_its_plan() {
        let cases = vec![(
            NodeKind::Flatten { input: NodeId(0) },
            int_type(),
            "which is not in the plan",
        )];

        assert_rejections(&Plan::new(), cases);
    }

    #[test]
    fn a_literal_is_present_and_of_type_type_exactly_when_it_holds_a_type() {
        let plan = Plan::new();
        let int = Scalar::Type(TypeValue {
            kind: TypeValueKind::Primitive(prim("int")),
            optional: true,
        });
        let holds_type = || NodeKind::Literal { value: int.clone() };
        let holds_int = || NodeKind::Literal {
            value: Scalar::Int(1),
        };
        let type_type = NqlType {
            kind: Kind::Primitive(PrimitiveType::Type),
            optional: false,
        };

        add(&plan, holds_type(), type_type.clone());
        add(&plan, holds_int(), int_type());

        assert_rejections(
            &plan,
            vec![
                (
                    holds_int(),
                    optional(int_type()),
                    "LiteralNode output is optional",
                ),
                (holds_int(), type_type, "does not have type"),
                (holds_type(), int_type(), "does not have type"),
            ],
        );
    }

    #[test]
    fn a_structs_fields_start_with_its_cardinality() {
        let mut plan = Plan::new();
        let (a, b) = (axis("a"), axis("b"));
        let xs = add_scan(&mut plan, "xs", lists(int_type(), &[&a]));
        let row = |plan: &Plan, name: &str, output_type: NqlType| {
            let kind = NodeKind::Struct {
                fields: vec![(name.to_string(), xs)],
            };
            (plan.clone(), kind, output_type)
        };
        let of_int = struct_of(&[("x", int_type())]);

        let (p, kind, output_type) = row(&plan, "x", lists(of_int.clone(), &[&a]));
        add(&p, kind, output_type);
        let (empty, empty_type) = NodeKind::empty_struct();
        add(&plan, empty.clone(), empty_type.clone());

        assert_rejections(
            &plan,
            vec![
                (
                    empty,
                    lists(empty_type, &[&a]),
                    "a struct without fields is one struct",
                ),
                (
                    row(&plan, "x", of_int.clone()).1,
                    optional(of_int.clone()),
                    "StructNode output struct is optional",
                ),
                (
                    row(&plan, "x", of_int.clone()).1,
                    lists(of_int, &[&b]),
                    "StructNode field 'x'",
                ),
            ],
        );
    }

    #[test]
    fn a_projections_value_is_per_row_of_its_first_axes() {
        let mut plan = Plan::new();
        let (a, b) = (axis("a"), axis("b"));
        let maybe = optional_axis(&a);
        let xs = add_scan(&mut plan, "xs", lists(int_type(), &[&a]));
        let value = add_scan(&mut plan, "v", lists(int_type(), &[&a]));
        let other = add_scan(&mut plan, "w", lists(int_type(), &[&b]));
        let rows = add_scan(&mut plan, "os", lists(optional(int_type()), &[&a]));
        let step = |input, value, depth| NodeKind::Projection {
            input,
            value,
            depth,
        };
        let ints = lists(int_type(), &[&a]);

        add(&plan, step(xs, value, 1), ints.clone());
        // Where the input's row is optional, so is the output.
        add(
            &plan,
            step(rows, value, 1),
            lists(optional(int_type()), &[&a]),
        );
        let lists_only = add_scan(&mut plan, "ms", lists(int_type(), &[&maybe]));
        add(&plan, step(lists_only, value, 0), optional_value_type(&a));

        assert_rejections(
            &plan,
            vec![
                (
                    step(xs, value, 2),
                    ints.clone(),
                    "ProjectionNode depth 2 is past",
                ),
                (
                    step(xs, other, 1),
                    ints.clone(),
                    "does not start with its input's",
                ),
                (step(rows, value, 1), ints.clone(), "not its value's type"),
                (
                    step(xs, value, 1),
                    lists(float_type(), &[&a]),
                    "not its value's type",
                ),
            ],
        );
    }

    /// An optional list of ints along `axis`.
    fn optional_value_type(axis: &Axis) -> NqlType {
        lists(int_type(), &[&optional_axis(axis)])
    }

    #[test]
    fn a_list_literal_mints_the_axes_past_its_context() {
        let mut plan = Plan::new();
        let (k, inner) = (axis("k"), axis("inner"));
        let one = literal(&mut plan, 1);
        let text = add_scan(&mut plan, "t", text_type());
        let nested = add_scan(&mut plan, "n", lists(int_type(), &[&inner]));
        let outer = add_scan(&mut plan, "ks", lists(int_type(), &[&k]));
        let list = |elements: &[NodeId], depth| NodeKind::ListLiteral {
            elements: elements.to_vec(),
            depth,
        };
        let (l, m) = (minted(Minted::Literal), minted(Minted::Literal));
        let ints = lists(int_type(), &[&l]);

        add(&plan, list(&[one, one], 0), ints.clone());
        add(&plan, list(&[outer], 1), lists(int_type(), &[&k, &l]));
        add(&plan, list(&[nested], 0), lists(int_type(), &[&l, &m]));

        assert_rejections(
            &plan,
            vec![
                (
                    list(&[], 0),
                    ints.clone(),
                    "ListLiteralNode has no elements",
                ),
                (list(&[one], 1), ints.clone(), "leaves no list axis"),
                (
                    list(&[one], 1),
                    lists(int_type(), &[&k, &l]),
                    "does not start with its context",
                ),
                (list(&[one, text], 0), ints.clone(), "have no common type"),
                (
                    list(&[one], 0),
                    lists(int_type(), &[&optional_axis(&l)]),
                    "ListLiteralNode list is optional",
                ),
                (
                    list(&[one], 0),
                    lists(float_type(), &[&l]),
                    "is not its elements' common type",
                ),
                (
                    list(&[nested], 0),
                    lists(int_type(), &[&l, &l]),
                    "mints one alignment for two axes",
                ),
                (
                    list(&[one], 0),
                    lists(int_type(), &[&k]),
                    "is not minted as literal",
                ),
                (
                    list(&[nested], 0),
                    lists(int_type(), &[&m, &inner]),
                    "is not minted as literal",
                ),
            ],
        );

        // An axis minted as literal that an element already has.
        let again = add_scan(&mut plan, "again", lists(int_type(), &[&l]));
        assert_rejections(
            &plan,
            vec![(
                list(&[again], 0),
                lists(int_type(), &[&m, &l]),
                "does not mint a fresh alignment",
            )],
        );
    }

    #[test]
    fn a_field_access_reads_a_field_under_its_producers_axes() {
        let mut plan = Plan::new();
        let (a, b) = (axis("a"), axis("b"));
        let row = struct_of(&[("n", int_type())]);
        let rows = add_scan(&mut plan, "rows", lists(row, &[&a]));
        let ints = add_scan(&mut plan, "ints", lists(int_type(), &[&a]));
        let read = |producer, name: &str| NodeKind::FieldAccess {
            producer,
            field_name: name.to_string(),
        };
        let output = lists(int_type(), &[&a]);

        add(&plan, read(rows, "n"), output.clone());

        assert_rejections(
            &plan,
            vec![
                (
                    read(rows, "n"),
                    lists(int_type(), &[&b]),
                    "does not start with producer",
                ),
                (read(ints, "n"), output.clone(), "producer is not a struct"),
                (read(rows, "m"), output, "no field 'm'"),
                (
                    read(rows, "n"),
                    lists(float_type(), &[&a]),
                    "effective type of field 'n'",
                ),
            ],
        );
    }

    #[test]
    fn a_lift_zips_the_first_axes_and_repeats_over_the_next() {
        let mut plan = Plan::new();
        let (a, b, c) = (axis("a"), axis("b"), axis("c"));
        let one = literal(&mut plan, 1);
        let donor = add_scan(&mut plan, "ab", lists(int_type(), &[&a, &b]));
        let xs = add_scan(&mut plan, "a", lists(int_type(), &[&a]));
        let cs = add_scan(&mut plan, "c", lists(int_type(), &[&c]));
        let lift = |producer, zip_depth, depth| NodeKind::Lift {
            producer,
            donor,
            zip_depth,
            depth,
        };
        let both = lists(int_type(), &[&a, &b]);

        add(&plan, lift(one, 0, 2), both.clone());
        add(&plan, lift(one, 0, 1), lists(int_type(), &[&a]));
        add(&plan, lift(xs, 1, 2), both.clone());
        add(&plan, lift(cs, 0, 1), lists(int_type(), &[&a, &c]));

        assert_rejections(
            &plan,
            vec![
                (lift(one, 0, 3), both.clone(), "LiftNode depth 3 is past"),
                (lift(one, 1, 1), both.clone(), "leaves no donor level"),
                (
                    lift(cs, 1, 2),
                    both.clone(),
                    "differ in their first 1 levels",
                ),
                (
                    lift(one, 1, 2),
                    both.clone(),
                    "differ in their first 1 levels",
                ),
                (
                    lift(one, 0, 2),
                    lists(int_type(), &[&a]),
                    "inconsistent with producer",
                ),
                (
                    lift(one, 0, 2),
                    lists(optional(int_type()), &[&a, &b]),
                    "element optional differs",
                ),
            ],
        );
    }

    #[test]
    fn a_filter_mints_the_axis_it_filters() {
        let mut plan = Plan::new();
        let (a, b, rows) = (axis("a"), axis("b"), minted(Minted::Rows));
        let input = add_scan(&mut plan, "ab", lists(int_type(), &[&a, &b]));
        let single = add_scan(&mut plan, "n", int_type());
        let keep = add_scan(&mut plan, "p", lists(bool_type(), &[&a]));
        let maybe = add_scan(&mut plan, "q", lists(optional(bool_type()), &[&a]));
        let other = add_scan(&mut plan, "o", lists(bool_type(), &[&b]));
        let flag = add_scan(&mut plan, "f", bool_type());
        let filter = |input, predicate| NodeKind::Filter { input, predicate };
        let kept = lists(int_type(), &[&rows, &b]);

        add(&plan, filter(input, keep), kept.clone());

        assert_rejections(
            &plan,
            vec![
                (
                    filter(single, keep),
                    int_type(),
                    "input has empty cardinality",
                ),
                (
                    filter(input, flag),
                    kept.clone(),
                    "predicate has empty cardinality",
                ),
                (filter(input, other), kept.clone(), "does not start input"),
                (
                    filter(input, keep),
                    lists(int_type(), &[&rows]),
                    "does not keep the other axes",
                ),
                (
                    filter(input, keep),
                    lists(int_type(), &[&rows, &a]),
                    "does not keep the other axes",
                ),
                (
                    filter(input, keep),
                    lists(int_type(), &[&a, &b]),
                    "does not mint a fresh alignment",
                ),
                (
                    filter(input, keep),
                    lists(optional(int_type()), &[&rows, &b]),
                    "element optional differs",
                ),
                (
                    filter(input, keep),
                    lists(int_type(), &[&optional_axis(&rows), &b]),
                    "list optional differs",
                ),
                (filter(input, maybe), kept, "predicate is optional"),
                (
                    filter(input, keep),
                    lists(int_type(), &[&minted(Minted::Groups), &b]),
                    "is not minted as rows",
                ),
            ],
        );
    }

    /// The `{key, value}` rows of a group of `{k, n}` rows by `k`.
    fn group_type(key: NqlType, value: NqlType, groups: &[&Axis]) -> NqlType {
        lists(struct_of(&[("key", key), ("value", value)]), groups)
    }

    #[test]
    fn a_group_by_gives_keys_and_rows() {
        let mut plan = Plan::new();
        let (a, b) = (axis("a"), axis("b"));
        let groups = minted(Minted::Groups);
        let values = minted(Minted::Value);
        let row = struct_of(&[("k", int_type()), ("n", int_type())]);
        let key = struct_of(&[("k", int_type())]);
        let rest = struct_of(&[("n", int_type())]);
        let value = lists(rest.clone(), &[&values]);
        let input = add_scan(&mut plan, "rows", lists(row.clone(), &[&a]));
        let keys = add_scan(&mut plan, "keys", lists(key.clone(), &[&a]));
        let far = add_scan(&mut plan, "far", lists(key.clone(), &[&b]));
        let ints = add_scan(&mut plan, "ints", lists(int_type(), &[&a]));
        let maybe = add_scan(&mut plan, "maybe", lists(optional(row.clone()), &[&a]));
        let deep = add_scan(&mut plan, "deep", lists(row.clone(), &[&a, &b]));
        let deep_keys = add_scan(&mut plan, "dk", lists(key.clone(), &[&a, &b]));
        let single = add_scan(&mut plan, "single", row);
        let single_key = add_scan(&mut plan, "sk", key.clone());
        let group = |input, key| NodeKind::GroupBy { input, key };
        let output = group_type(key.clone(), value.clone(), &[&groups]);

        add(&plan, group(input, keys), output.clone());

        let with = |value: NqlType| group_type(key.clone(), value, &[&groups]);
        let two_axes = group_type(key.clone(), value.clone(), &[&b, &groups]);
        assert_rejections(
            &plan,
            vec![
                (group(input, far), output.clone(), "GroupByNode key at"),
                (
                    group(single, single_key),
                    int_type(),
                    "output has empty cardinality",
                ),
                (
                    group(deep, deep_keys),
                    output.clone(),
                    "is not one axis past its context",
                ),
                (
                    group(input, keys),
                    two_axes.clone(),
                    "is not one axis past its context",
                ),
                (
                    group(deep, deep_keys),
                    two_axes,
                    "is not one axis past its context",
                ),
                (
                    group(maybe, keys),
                    output.clone(),
                    "input has optional elements",
                ),
                (
                    group(input, keys),
                    group_type(key.clone(), value.clone(), &[&optional_axis(&groups)]),
                    "groups list is not optional exactly where",
                ),
                (
                    group(input, keys),
                    group_type(key.clone(), value.clone(), &[&a]),
                    "does not mint a fresh alignment for its groups",
                ),
                (group(ints, keys), output.clone(), "input is not a struct"),
                (
                    group(input, keys),
                    lists(int_type(), &[&groups]),
                    "output is not a struct",
                ),
                (
                    group(input, keys),
                    lists(struct_of(&[("key", key.clone())]), &[&groups]),
                    "are not ['key', 'value']",
                ),
                (
                    group(input, keys),
                    group_type(rest.clone(), value.clone(), &[&groups]),
                    "is not its key's element",
                ),
                (
                    group(input, keys),
                    with(int_type()),
                    "is not a list of structs",
                ),
                (
                    group(input, keys),
                    with(lists(struct_of(&[("m", int_type())]), &[&values])),
                    "has fields its input does not",
                ),
                (
                    group(input, keys),
                    with(lists(struct_of(&[("n", float_type())]), &[&values])),
                    "has fields its input does not",
                ),
                (
                    group(input, keys),
                    with(lists(rest.clone(), &[&a])),
                    "does not mint a fresh alignment (input",
                ),
                (
                    group(input, keys),
                    group_type(key.clone(), value.clone(), &[&minted(Minted::Rows)]),
                    "are not minted as groups",
                ),
                (
                    group(input, keys),
                    with(lists(rest, &[&b])),
                    "is not minted as a value",
                ),
            ],
        );
    }

    #[test]
    fn a_flatten_concatenates_the_axes_past_its_context() {
        let mut plan = Plan::new();
        let (a, b, rows) = (axis("a"), axis("b"), minted(Minted::Rows));
        let input = add_scan(&mut plan, "ab", lists(int_type(), &[&a, &b]));
        let maybe_a = optional_axis(&a);
        let optional_input = add_scan(&mut plan, "ms", lists(int_type(), &[&maybe_a, &b]));
        let flat = add_scan(&mut plan, "a", lists(int_type(), &[&a]));
        let flatten = |input| NodeKind::Flatten { input };
        let output = lists(int_type(), &[&rows]);

        add(&plan, flatten(input), output.clone());
        add(
            &plan,
            flatten(optional_input),
            lists(int_type(), &[&optional_axis(&rows)]),
        );

        assert_rejections(
            &plan,
            vec![
                (
                    flatten(input),
                    lists(float_type(), &[&rows]),
                    "differs from input element",
                ),
                (
                    flatten(input),
                    lists(optional(int_type()), &[&rows]),
                    "element optional differs",
                ),
                (flatten(input), int_type(), "output has empty cardinality"),
                (flatten(flat), output.clone(), "does not have two axes past"),
                (
                    flatten(input),
                    lists(int_type(), &[&b, &rows]),
                    "does not have two axes past",
                ),
                (
                    flatten(optional_input),
                    output,
                    "list is not optional exactly where",
                ),
                (
                    flatten(input),
                    lists(int_type(), &[&a]),
                    "does not mint a fresh",
                ),
                (
                    flatten(input),
                    lists(int_type(), &[&minted(Minted::Groups)]),
                    "is not minted as rows",
                ),
            ],
        );
    }

    #[test]
    fn a_function_takes_its_signatures_arguments_at_its_own_axes() {
        let mut plan = Plan::new();
        let (a, b) = (axis("a"), axis("b"));
        let xs = add_scan(&mut plan, "xs", lists(int_type(), &[&a]));
        let maybe = add_scan(&mut plan, "os", lists(optional(int_type()), &[&a]));
        let ys = add_scan(&mut plan, "ys", lists(int_type(), &[&b]));
        let sum = |arguments: &[NodeId]| NodeKind::Function {
            signature: ScalarSignature::new(plus(), 0),
            arguments: arguments.to_vec(),
        };
        let output = lists(int_type(), &[&a]);

        add(&plan, sum(&[xs, xs]), output.clone());
        add(&plan, sum(&[xs, maybe]), lists(optional(int_type()), &[&a]));

        assert_rejections(
            &plan,
            vec![
                (sum(&[]), output.clone(), "FunctionNode has no arguments"),
                (sum(&[xs]), output.clone(), "does not take its arguments"),
                (
                    sum(&[xs, xs]),
                    lists(float_type(), &[&a]),
                    "is not its signature's result",
                ),
                (sum(&[xs, ys]), output.clone(), "FunctionNode argument 1"),
                (
                    sum(&[xs, maybe]),
                    output,
                    "not optional exactly where an argument is",
                ),
            ],
        );
    }

    #[test]
    fn an_aggregate_folds_one_axis_past_its_context() {
        let mut plan = Plan::new();
        let (a, b) = (axis("a"), axis("b"));
        let flags = add_scan(&mut plan, "ab", lists(bool_type(), &[&a, &b]));
        let maybe_b = optional_axis(&b);
        let maybe = add_scan(&mut plan, "ms", lists(bool_type(), &[&a, &maybe_b]));
        let all = |operand| NodeKind::Aggregate {
            signature: aggregate_signature(TestAggregate::All, &bool_type()),
            operand,
        };
        let per_row = lists(bool_type(), &[&a]);

        let id = plan.add(all(flags), per_row.clone());
        add(&plan, all(maybe), lists(optional(bool_type()), &[&a]));

        assert_eq!(plan.context_depth(id), 1);
        let ints = add_scan(&mut plan, "ints", lists(int_type(), &[&a, &b]));
        assert_rejections(
            &plan,
            vec![
                (
                    all(flags),
                    lists(bool_type(), &[&a, &b]),
                    "leaves nothing of operand",
                ),
                (all(ints), per_row.clone(), "AggregateNode signature is for"),
                (
                    all(flags),
                    lists(int_type(), &[&a]),
                    "is not its signature's result",
                ),
                (all(maybe), per_row, "is not its signature's result"),
            ],
        );
    }

    #[test]
    fn an_aggregate_mints_the_first_lists_of_its_result() {
        let mut plan = Plan::new();
        let (a, shared, other, deep) = (axis("a"), axis("s"), axis("o"), axis("d"));
        // Rows of `{x, y, z}`, where `x` and `y` share an alignment.
        let row = struct_of(&[
            ("x", lists(int_type(), &[&shared])),
            ("y", lists(int_type(), &[&shared])),
            ("z", lists(int_type(), &[&other, &deep])),
        ]);
        let rows = add_scan(&mut plan, "rows", lists(row.clone(), &[&a]));
        let single = || NodeKind::Aggregate {
            signature: aggregate_signature(TestAggregate::Single, &row),
            operand: rows,
        };
        let (p, q) = (minted(Minted::Picked), minted(Minted::Picked));
        let picked = |x: &Axis, y: &Axis, z: &Axis, inside: &Axis| {
            struct_of(&[
                ("x", lists(int_type(), &[x])),
                ("y", lists(int_type(), &[y])),
                ("z", lists(int_type(), &[z, inside])),
            ])
        };

        add(&plan, single(), picked(&p, &p, &q, &deep));

        assert_rejections(
            &plan,
            vec![
                (
                    single(),
                    picked(&p, &p, &q, &axis("new")),
                    "changes an alignment inside a first list",
                ),
                (
                    single(),
                    picked(&shared, &shared, &q, &deep),
                    "does not mint a fresh",
                ),
                (
                    single(),
                    picked(&minted(Minted::Rows), &p, &q, &deep),
                    "is not minted as picked",
                ),
                (
                    single(),
                    picked(&p, &q, &q, &deep),
                    "do not share alignments",
                ),
                (
                    single(),
                    picked(&p, &p, &p, &deep),
                    "do not share alignments",
                ),
            ],
        );
    }

    #[test]
    fn an_aggregate_adds_no_other_alignment() {
        // Inside a first list the output has the signature's alignments, which
        // must be the operand's.
        let mut plan = Plan::new();
        let (a, b, c) = (axis("a"), axis("b"), axis("c"));
        let nested = add_scan(&mut plan, "abc", lists(int_type(), &[&a, &b, &c]));
        let single = |inside: &Axis| {
            let element = lists(int_type(), &[&b, inside]);
            NodeKind::Aggregate {
                signature: aggregate_signature(TestAggregate::Single, &element),
                operand: nested,
            }
        };
        let p = minted(Minted::Picked);
        let foreign = axis("foreign");

        add(&plan, single(&c), lists(int_type(), &[&p, &c]));

        assert_rejections(
            &plan,
            vec![(
                single(&foreign),
                lists(int_type(), &[&p, &foreign]),
                "neither its operand's nor minted here",
            )],
        );
    }

    #[test]
    fn a_cast_converts_the_element_and_keeps_the_axes() {
        let mut plan = Plan::new();
        let (a, b) = (axis("a"), axis("b"));
        let ints = add_scan(&mut plan, "ints", lists(int_type(), &[&a]));
        let texts = add_scan(&mut plan, "texts", lists(text_type(), &[&a]));
        let conversion = TestTypes::new()
            .conversion(&prim("int"), &prim("float"))
            .expect("declared");
        let cast = |operand, cast_if| NodeKind::Cast {
            operand,
            conversion: conversion.clone(),
            cast_if,
        };
        let floats = lists(float_type(), &[&a]);

        add(&plan, cast(ints, false), floats.clone());

        assert_rejections(
            &plan,
            vec![
                (
                    cast(ints, true),
                    floats.clone(),
                    "cast_if comes with explicit casts",
                ),
                (cast(texts, false), floats, "does not take its operand"),
                (
                    cast(ints, false),
                    lists(int_type(), &[&a]),
                    "does not give its output",
                ),
                (
                    cast(ints, false),
                    lists(float_type(), &[&b]),
                    "differs from operand",
                ),
                (
                    cast(ints, false),
                    lists(optional(float_type()), &[&a]),
                    "not optional exactly where its operand is",
                ),
            ],
        );
    }

    #[test]
    fn a_coalesce_resolves_an_optional_value() {
        let mut plan = Plan::new();
        let (a, b) = (axis("a"), axis("b"));
        let value = add_scan(&mut plan, "v", lists(optional(int_type()), &[&a]));
        let present = add_scan(&mut plan, "p", lists(int_type(), &[&a]));
        let far = add_scan(&mut plan, "f", lists(int_type(), &[&b]));
        let floats = add_scan(&mut plan, "x", lists(float_type(), &[&a]));
        let coalesce = |value, fallback| NodeKind::Coalesce { value, fallback };
        let ints = lists(int_type(), &[&a]);

        add(&plan, coalesce(value, present), ints.clone());

        assert_rejections(
            &plan,
            vec![
                (
                    coalesce(present, present),
                    ints.clone(),
                    "value is not optional",
                ),
                (coalesce(value, far), ints.clone(), "differ in cardinality"),
                (
                    coalesce(value, present),
                    lists(optional(int_type()), &[&a]),
                    "differs from its fallback's",
                ),
                (
                    coalesce(value, floats),
                    ints,
                    "element differs from its value's",
                ),
            ],
        );
    }

    #[test]
    fn has_value_tells_whether_an_optional_level_is_present() {
        let mut plan = Plan::new();
        let (a, b) = (axis("a"), axis("b"));
        let value = add_scan(&mut plan, "v", lists(optional(int_type()), &[&a]));
        let has = |operand| NodeKind::HasValue { operand };
        let flags = lists(bool_type(), &[&a]);
        let present = add_scan(&mut plan, "p", lists(int_type(), &[&a]));

        add(&plan, has(value), flags.clone());

        assert_rejections(
            &plan,
            vec![
                (has(present), flags, "operand is not optional"),
                (
                    has(value),
                    lists(bool_type(), &[&b]),
                    "is not at the operand's enclosing context",
                ),
                (has(value), lists(int_type(), &[&a]), "output is not bool"),
                (
                    has(value),
                    lists(optional(bool_type()), &[&a]),
                    "output is optional",
                ),
            ],
        );
    }

    #[test]
    fn assert_present_makes_one_level_present() {
        let mut plan = Plan::new();
        let a = axis("a");
        let value = add_scan(&mut plan, "v", lists(optional(int_type()), &[&a]));
        let assert_present = |depth| NodeKind::AssertPresent {
            operand: value,
            depth,
        };
        let ints = lists(int_type(), &[&a]);

        add(&plan, assert_present(1), ints.clone());

        assert_rejections(
            &plan,
            vec![
                (assert_present(2), ints.clone(), "depth 2 is past"),
                (assert_present(0), ints, "operand is not optional"),
                (
                    assert_present(1),
                    lists(float_type(), &[&a]),
                    "is not its operand made present",
                ),
            ],
        );
    }

    #[test]
    fn a_struct_is_built_from_fields_at_its_rows() {
        let mut plan = Plan::new();
        let one = literal(&mut plan, 1);
        let id = add_struct(&mut plan, &[("n", one)], struct_of(&[("n", int_type())]));

        assert_eq!(plan.len(), 2);
        assert_eq!(plan.output_type(id), &struct_of(&[("n", int_type())]));
    }
}
