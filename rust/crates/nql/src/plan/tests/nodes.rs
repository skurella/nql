//! The checks each node makes on construction: valid nodes build, and each
//! check fires on a broken node.

use super::*;
use crate::plan::node::aggregate_context_depth;
use crate::types::cardinality::Minted;

fn xs_plan() -> (Plan, Alignment, NodeId) {
    let xs = Alignment::catalog("xs");
    let mut plan = Plan::new();
    let scan = plan.add(NodeKind::Scan { key: "xs".into() }, list("int", &[&xs]));
    (plan, xs, scan)
}

fn literal(plan: &mut Plan, value: i64) -> NodeId {
    plan.add(
        NodeKind::Literal {
            value: Value::Int(value),
        },
        scalar("int"),
    )
}

fn with_optional_list(name: &str, a: &Alignment) -> NqlType {
    NqlType::new(
        Element::primitive(name),
        vec![Axis::new(a.clone(), true)],
        false,
    )
}

// --- Literal ----------------------------------------------------------------------

#[test]
#[should_panic(expected = "LiteralNode output is optional")]
fn literal_output_is_not_optional() {
    Plan::new().add(
        NodeKind::Literal {
            value: Value::Int(1),
        },
        optional_scalar("int"),
    );
}

#[test]
#[should_panic(expected = "which is not in the plan")]
fn a_node_reads_only_nodes_of_its_plan() {
    let mut plan = Plan::new();
    plan.add(NodeKind::Flatten { input: NodeId(7) }, scalar("int"));
}

// --- Projection -------------------------------------------------------------------

#[test]
fn projection_builds_in_both_shapes() {
    let (mut plan, xs, scan) = xs_plan();
    let one = literal(&mut plan, 1);
    plan.add(
        NodeKind::Projection {
            fields: vec![("n".into(), one)],
            input: None,
        },
        strukt(&[("n", scalar("int"))], vec![]),
    );
    // A projection without fields may read an input with more axes.
    let inner = Alignment::catalog("xs.inner");
    let nested = plan.add(
        NodeKind::Scan {
            key: "nested".into(),
        },
        list("int", &[&xs, &inner]),
    );
    plan.add(
        NodeKind::Projection {
            fields: vec![],
            input: Some(nested),
        },
        strukt(&[], axes(&[&xs])),
    );
    plan.add(
        NodeKind::Projection {
            fields: vec![("x".into(), scan)],
            input: Some(scan),
        },
        strukt(&[("x", list("int", &[&xs]))], axes(&[&xs])),
    );
}

#[test]
#[should_panic(expected = "a projection with table output")]
fn projection_with_table_output_needs_an_input() {
    let (mut plan, xs, _) = xs_plan();
    plan.add(
        NodeKind::Projection {
            fields: vec![],
            input: None,
        },
        strukt(&[], axes(&[&xs])),
    );
}

#[test]
#[should_panic(expected = "a projection with single-struct output takes no input")]
fn projection_with_single_output_takes_no_input() {
    let (mut plan, _, scan) = xs_plan();
    plan.add(
        NodeKind::Projection {
            fields: vec![],
            input: Some(scan),
        },
        strukt(&[], vec![]),
    );
}

#[test]
#[should_panic(expected = "ProjectionNode input")]
fn projection_with_fields_has_its_inputs_cardinality() {
    let (mut plan, xs, scan) = xs_plan();
    let inner = Alignment::catalog("inner");
    let one = plan.add(
        NodeKind::Scan { key: "ys".into() },
        list("int", &[&xs, &inner]),
    );
    plan.add(
        NodeKind::Projection {
            fields: vec![("a".into(), one)],
            input: Some(scan),
        },
        strukt(&[("a", scalar("int"))], axes(&[&xs, &inner])),
    );
}

#[test]
#[should_panic(expected = "ProjectionNode output struct is optional")]
fn projection_output_is_not_optional() {
    let mut ty = strukt(&[], vec![]);
    ty.optional = true;
    Plan::new().add(
        NodeKind::Projection {
            fields: vec![],
            input: None,
        },
        ty,
    );
}

#[test]
#[should_panic(expected = "ProjectionNode field \"n\"")]
fn projection_fields_start_with_the_output_cardinality() {
    let (mut plan, xs, scan) = xs_plan();
    let one = literal(&mut plan, 1);
    plan.add(
        NodeKind::Projection {
            fields: vec![("n".into(), one)],
            input: Some(scan),
        },
        strukt(&[("n", scalar("int"))], axes(&[&xs])),
    );
}

// --- ListLiteral ------------------------------------------------------------------

#[test]
fn list_literal_builds() {
    let mut plan = Plan::new();
    let one = literal(&mut plan, 1);
    let two = literal(&mut plan, 2);
    let minted = Alignment::minted(Minted::Literal);
    plan.add(
        NodeKind::ListLiteral {
            elements: vec![one, two],
            depth: 0,
        },
        list("int", &[&minted]),
    );
}

#[test]
#[should_panic(expected = "ListLiteralNode has no elements")]
fn list_literal_has_elements() {
    let minted = Alignment::minted(Minted::Literal);
    Plan::new().add(
        NodeKind::ListLiteral {
            elements: vec![],
            depth: 0,
        },
        list("int", &[&minted]),
    );
}

#[test]
#[should_panic(expected = "ListLiteralNode depth 1 leaves no list axis")]
fn list_literal_depth_leaves_a_list_axis() {
    let mut plan = Plan::new();
    let one = literal(&mut plan, 1);
    let minted = Alignment::minted(Minted::Literal);
    plan.add(
        NodeKind::ListLiteral {
            elements: vec![one],
            depth: 1,
        },
        list("int", &[&minted]),
    );
}

#[test]
#[should_panic(expected = "ListLiteralNode elements have no common type")]
fn list_literal_elements_have_a_common_type() {
    let mut plan = Plan::new();
    let one = literal(&mut plan, 1);
    let text = plan.add(
        NodeKind::Literal {
            value: Value::Text("a".into()),
        },
        scalar("text"),
    );
    let minted = Alignment::minted(Minted::Literal);
    plan.add(
        NodeKind::ListLiteral {
            elements: vec![one, text],
            depth: 0,
        },
        list("int", &[&minted]),
    );
}

#[test]
#[should_panic(expected = "ListLiteralNode axis is not minted as literal")]
fn list_literal_axis_is_minted_as_literal() {
    let mut plan = Plan::new();
    let one = literal(&mut plan, 1);
    let minted = Alignment::minted(Minted::Rows);
    plan.add(
        NodeKind::ListLiteral {
            elements: vec![one],
            depth: 0,
        },
        list("int", &[&minted]),
    );
}

#[test]
#[should_panic(expected = "ListLiteralNode does not mint a fresh alignment")]
fn list_literal_alignment_is_fresh() {
    let mut plan = Plan::new();
    let minted = Alignment::minted(Minted::Literal);
    // An element already at the alignment the node would mint.
    let element = plan.add(NodeKind::Scan { key: "xs".into() }, list("int", &[&minted]));
    let inner = Alignment::minted(Minted::Literal);
    // [[...]]: the element is a list, so the output has two axes past K.
    plan.add(
        NodeKind::ListLiteral {
            elements: vec![element],
            depth: 0,
        },
        list("int", &[&minted, &inner]),
    );
}

#[test]
#[should_panic(expected = "ListLiteralNode list is optional")]
fn list_literal_list_is_present() {
    let mut plan = Plan::new();
    let one = literal(&mut plan, 1);
    let minted = Alignment::minted(Minted::Literal);
    plan.add(
        NodeKind::ListLiteral {
            elements: vec![one],
            depth: 0,
        },
        with_optional_list("int", &minted),
    );
}

// --- FieldAccess ------------------------------------------------------------------

fn rows_plan() -> (Plan, Alignment, NodeId) {
    let rows = Alignment::catalog("rows");
    let mut plan = Plan::new();
    let ty = strukt(
        &[("a", scalar("int")), ("b", scalar("text"))],
        axes(&[&rows]),
    );
    let scan = plan.add(NodeKind::Scan { key: "rows".into() }, ty);
    (plan, rows, scan)
}

#[test]
fn field_access_builds_and_reads_an_optional_struct() {
    let (mut plan, rows, scan) = rows_plan();
    plan.add(
        NodeKind::FieldAccess {
            producer: scan,
            field_name: "a".into(),
        },
        list("int", &[&rows]),
    );
}

#[test]
#[should_panic(expected = "FieldAccessNode output is not the effective type of field \"b\"")]
fn field_access_has_the_fields_effective_type() {
    let (mut plan, rows, scan) = rows_plan();
    plan.add(
        NodeKind::FieldAccess {
            producer: scan,
            field_name: "b".into(),
        },
        list("int", &[&rows]),
    );
}

#[test]
#[should_panic(expected = "FieldAccessNode producer is not a struct")]
fn field_access_producer_is_a_struct() {
    let (mut plan, xs, scan) = xs_plan();
    plan.add(
        NodeKind::FieldAccess {
            producer: scan,
            field_name: "a".into(),
        },
        list("int", &[&xs]),
    );
}

#[test]
#[should_panic(expected = "FieldAccessNode output")]
fn field_access_output_starts_with_the_producers_cardinality() {
    let (mut plan, _, scan) = rows_plan();
    plan.add(
        NodeKind::FieldAccess {
            producer: scan,
            field_name: "a".into(),
        },
        scalar("int"),
    );
}

// --- Lift -------------------------------------------------------------------------

#[test]
fn lift_builds() {
    let (mut plan, xs, scan) = xs_plan();
    let one = literal(&mut plan, 1);
    plan.add(
        NodeKind::Lift {
            producer: one,
            donor: scan,
            zip_depth: 0,
        },
        list("int", &[&xs]),
    );
    // Zipped on the first level, broadcast over the donor's second.
    let inner = Alignment::catalog("xs.inner");
    let donor = plan.add(
        NodeKind::Scan { key: "n".into() },
        list("int", &[&xs, &inner]),
    );
    plan.add(
        NodeKind::Lift {
            producer: scan,
            donor,
            zip_depth: 1,
        },
        list("int", &[&xs, &inner]),
    );
}

#[test]
#[should_panic(expected = "zip_depth 1 leaves no donor level")]
fn lift_zip_depth_leaves_a_donor_level() {
    let (mut plan, xs, scan) = xs_plan();
    let one = literal(&mut plan, 1);
    plan.add(
        NodeKind::Lift {
            producer: one,
            donor: scan,
            zip_depth: 1,
        },
        list("int", &[&xs]),
    );
}

#[test]
#[should_panic(expected = "differ in their first 1 levels")]
fn lift_zips_equal_levels() {
    let (mut plan, xs, _) = xs_plan();
    let ys = Alignment::catalog("ys");
    let other = plan.add(NodeKind::Scan { key: "ys".into() }, list("int", &[&ys]));
    let donor = plan.add(NodeKind::Scan { key: "n".into() }, list("int", &[&xs, &ys]));
    plan.add(
        NodeKind::Lift {
            producer: other,
            donor,
            zip_depth: 1,
        },
        list("int", &[&xs, &ys]),
    );
}

#[test]
#[should_panic(expected = "LiftNode output")]
fn lift_output_is_the_donor_then_the_rest_of_the_producer() {
    let (mut plan, _, scan) = xs_plan();
    let one = literal(&mut plan, 1);
    plan.add(
        NodeKind::Lift {
            producer: one,
            donor: scan,
            zip_depth: 0,
        },
        scalar("int"),
    );
}

#[test]
#[should_panic(expected = "LiftNode output element optional differs from its producer's")]
fn lift_keeps_the_producers_optional() {
    let (mut plan, xs, scan) = xs_plan();
    let one = literal(&mut plan, 1);
    let mut output = list("int", &[&xs]);
    output.optional = true;
    plan.add(
        NodeKind::Lift {
            producer: one,
            donor: scan,
            zip_depth: 0,
        },
        output,
    );
}

// --- Filter -----------------------------------------------------------------------

fn filter_plan() -> (Plan, Alignment, NodeId, NodeId) {
    let (mut plan, xs, scan) = xs_plan();
    let predicate = plan.add(NodeKind::Scan { key: "keep".into() }, list("bool", &[&xs]));
    (plan, xs, scan, predicate)
}

#[test]
fn filter_builds_and_mints_rows() {
    let (mut plan, _, scan, predicate) = filter_plan();
    let rows = Alignment::minted(Minted::Rows);
    plan.add(
        NodeKind::Filter {
            input: scan,
            predicate,
        },
        list("int", &[&rows]),
    );
}

#[test]
#[should_panic(expected = "FilterNode input has empty cardinality")]
fn filter_input_is_a_list() {
    let (mut plan, _, _, predicate) = filter_plan();
    let one = literal(&mut plan, 1);
    plan.add(
        NodeKind::Filter {
            input: one,
            predicate,
        },
        scalar("int"),
    );
}

#[test]
#[should_panic(expected = "FilterNode predicate has empty cardinality")]
fn filter_predicate_is_a_list() {
    let (mut plan, xs, scan, _) = filter_plan();
    let flag = plan.add(
        NodeKind::Literal {
            value: Value::Bool(true),
        },
        scalar("bool"),
    );
    plan.add(
        NodeKind::Filter {
            input: scan,
            predicate: flag,
        },
        list("int", &[&xs]),
    );
}

#[test]
#[should_panic(expected = "does not start input")]
fn filter_predicate_starts_the_input() {
    let (mut plan, _, scan, _) = filter_plan();
    let ys = Alignment::catalog("ys");
    let predicate = plan.add(
        NodeKind::Scan {
            key: "other".into(),
        },
        list("bool", &[&ys]),
    );
    let rows = Alignment::minted(Minted::Rows);
    plan.add(
        NodeKind::Filter {
            input: scan,
            predicate,
        },
        list("int", &[&rows]),
    );
}

#[test]
#[should_panic(expected = "does not mint a fresh alignment for axis 0")]
fn filter_alignment_is_fresh() {
    let (mut plan, xs, scan, predicate) = filter_plan();
    plan.add(
        NodeKind::Filter {
            input: scan,
            predicate,
        },
        list("int", &[&xs]),
    );
}

#[test]
#[should_panic(expected = "FilterNode predicate is optional")]
fn filter_predicate_is_present() {
    let (mut plan, xs, scan, _) = filter_plan();
    let mut ty = list("bool", &[&xs]);
    ty.optional = true;
    let predicate = plan.add(
        NodeKind::Scan {
            key: "maybe".into(),
        },
        ty,
    );
    let rows = Alignment::minted(Minted::Rows);
    plan.add(
        NodeKind::Filter {
            input: scan,
            predicate,
        },
        list("int", &[&rows]),
    );
}

#[test]
#[should_panic(expected = "FilterNode output is not minted as rows")]
fn filter_alignment_is_minted_as_rows() {
    let (mut plan, _, scan, predicate) = filter_plan();
    let other = Alignment::minted(Minted::Groups);
    plan.add(
        NodeKind::Filter {
            input: scan,
            predicate,
        },
        list("int", &[&other]),
    );
}

#[test]
#[should_panic(expected = "FilterNode output list optional differs from its input's")]
fn filter_keeps_the_filtered_lists_optional() {
    let (mut plan, _, scan, predicate) = filter_plan();
    let rows = Alignment::minted(Minted::Rows);
    plan.add(
        NodeKind::Filter {
            input: scan,
            predicate,
        },
        with_optional_list("int", &rows),
    );
}

// --- GroupBy ----------------------------------------------------------------------

fn group_types(students: &Alignment) -> (NqlType, NqlType, NqlType) {
    let input = strukt(
        &[("name", scalar("text")), ("cohort", scalar("int"))],
        axes(&[students]),
    );
    let key = strukt(&[("cohort", scalar("int"))], axes(&[students]));
    let value = strukt(
        &[("name", scalar("text"))],
        axes(&[&Alignment::minted(Minted::Value)]),
    );
    let output = strukt(
        &[
            ("key", strukt(&[("cohort", scalar("int"))], vec![])),
            ("value", value.clone()),
        ],
        axes(&[&Alignment::minted(Minted::Groups)]),
    );
    (input, key, output)
}

fn group_plan() -> (Plan, NodeId, NodeId, NqlType) {
    let students = Alignment::catalog("students");
    let (input_type, key_type, output) = group_types(&students);
    let mut plan = Plan::new();
    let input = plan.add(
        NodeKind::Scan {
            key: "students".into(),
        },
        input_type,
    );
    let key = plan.add(
        NodeKind::Projection {
            fields: vec![],
            input: Some(input),
        },
        key_type,
    );
    (plan, input, key, output)
}

#[test]
fn group_by_builds() {
    let (mut plan, input, key, output) = group_plan();
    plan.add(NodeKind::GroupBy { input, key }, output);
}

#[test]
#[should_panic(expected = "GroupByNode output fields")]
fn group_by_output_has_key_and_value() {
    let (mut plan, input, key, _) = group_plan();
    let groups = Alignment::minted(Minted::Groups);
    let output = strukt(&[("key", scalar("int"))], axes(&[&groups]));
    plan.add(NodeKind::GroupBy { input, key }, output);
}

#[test]
#[should_panic(expected = "GroupByNode groups are not minted as groups")]
fn group_by_groups_are_minted_as_groups() {
    let (mut plan, input, key, output) = group_plan();
    let mut output = output;
    output.cardinality = axes(&[&Alignment::minted(Minted::Rows)]);
    plan.add(NodeKind::GroupBy { input, key }, output);
}

#[test]
#[should_panic(expected = "GroupByNode output value has fields its input does not")]
fn group_by_value_fields_are_the_inputs() {
    let (mut plan, input, key, _) = group_plan();
    let value = strukt(
        &[("extra", scalar("int"))],
        axes(&[&Alignment::minted(Minted::Value)]),
    );
    let output = strukt(
        &[
            ("key", strukt(&[("cohort", scalar("int"))], vec![])),
            ("value", value),
        ],
        axes(&[&Alignment::minted(Minted::Groups)]),
    );
    plan.add(NodeKind::GroupBy { input, key }, output);
}

#[test]
#[should_panic(expected = "GroupByNode value is not minted as a value")]
fn group_by_value_is_minted_as_a_value() {
    let (mut plan, input, key, _) = group_plan();
    let value = strukt(
        &[("name", scalar("text"))],
        axes(&[&Alignment::minted(Minted::Rows)]),
    );
    let output = strukt(
        &[
            ("key", strukt(&[("cohort", scalar("int"))], vec![])),
            ("value", value),
        ],
        axes(&[&Alignment::minted(Minted::Groups)]),
    );
    plan.add(NodeKind::GroupBy { input, key }, output);
}

#[test]
#[should_panic(expected = "GroupByNode input is an optional list or has optional elements")]
fn group_by_input_is_not_optional() {
    let students = Alignment::catalog("students");
    let (_, key_type, output) = group_types(&students);
    let mut plan = Plan::new();
    let mut input_type = strukt(
        &[("name", scalar("text")), ("cohort", scalar("int"))],
        axes(&[&students]),
    );
    input_type.optional = true;
    let input = plan.add(
        NodeKind::Scan {
            key: "students".into(),
        },
        input_type,
    );
    let key = plan.add(
        NodeKind::Projection {
            fields: vec![],
            input: Some(input),
        },
        key_type,
    );
    plan.add(NodeKind::GroupBy { input, key }, output);
}

#[test]
#[should_panic(expected = "GroupByNode key at")]
fn group_by_key_is_at_the_inputs_cardinality() {
    let (mut plan, input, _, output) = group_plan();
    let key = plan.add(
        NodeKind::Literal {
            value: Value::Int(1),
        },
        scalar("int"),
    );
    plan.add(NodeKind::GroupBy { input, key }, output);
}

// --- Flatten ----------------------------------------------------------------------

fn nested_plan() -> (Plan, Alignment, Alignment, NodeId) {
    let outer = Alignment::catalog("degrees");
    let inner = Alignment::catalog("degrees.years");
    let mut plan = Plan::new();
    let scan = plan.add(
        NodeKind::Scan { key: "ys".into() },
        list("int", &[&outer, &inner]),
    );
    (plan, outer, inner, scan)
}

#[test]
fn flatten_builds() {
    let (mut plan, _, _, scan) = nested_plan();
    let rows = Alignment::minted(Minted::Rows);
    plan.add(NodeKind::Flatten { input: scan }, list("int", &[&rows]));
}

#[test]
#[should_panic(expected = "FlattenNode input")]
fn flatten_needs_two_axes_past_its_context() {
    let (mut plan, _, _, _) = nested_plan();
    let rows = Alignment::minted(Minted::Rows);
    let flat = plan.add(NodeKind::Scan { key: "xs".into() }, list("int", &[&rows]));
    let again = Alignment::minted(Minted::Rows);
    plan.add(NodeKind::Flatten { input: flat }, list("int", &[&again]));
}

#[test]
#[should_panic(expected = "FlattenNode output is not minted as rows")]
fn flatten_is_minted_as_rows() {
    let (mut plan, _, _, scan) = nested_plan();
    let other = Alignment::minted(Minted::Groups);
    plan.add(NodeKind::Flatten { input: scan }, list("int", &[&other]));
}

#[test]
#[should_panic(expected = "does not mint a fresh alignment")]
fn flatten_alignment_is_fresh() {
    let (mut plan, outer, _, scan) = nested_plan();
    plan.add(NodeKind::Flatten { input: scan }, list("int", &[&outer]));
}

#[test]
#[should_panic(expected = "FlattenNode output element optional differs from its input's")]
fn flatten_keeps_the_element_optional() {
    let (mut plan, _, _, scan) = nested_plan();
    let rows = Alignment::minted(Minted::Rows);
    let mut ty = list("int", &[&rows]);
    ty.optional = true;
    plan.add(NodeKind::Flatten { input: scan }, ty);
}

#[test]
#[should_panic(expected = "FlattenNode input is an optional list")]
fn flatten_input_list_at_k_is_present() {
    let outer = Alignment::catalog("degrees");
    let inner = Alignment::catalog("degrees.years");
    let mut plan = Plan::new();
    let ty = NqlType::new(
        Element::primitive("int"),
        vec![Axis::new(outer, true), Axis::new(inner, false)],
        false,
    );
    let scan = plan.add(NodeKind::Scan { key: "ys".into() }, ty);
    let rows = Alignment::minted(Minted::Rows);
    plan.add(NodeKind::Flatten { input: scan }, list("int", &[&rows]));
}

// --- Binary and unary expressions ------------------------------------------------

#[test]
fn binary_expr_builds_and_is_optional_where_an_operand_is() {
    let (mut plan, xs, scan) = xs_plan();
    plan.add(
        NodeKind::BinaryExpr {
            signature: ge_int(),
            left: scan,
            right: scan,
        },
        list("bool", &[&xs]),
    );
    let mut maybe = list("int", &[&xs]);
    maybe.optional = true;
    let optional = plan.add(
        NodeKind::Scan {
            key: "maybe".into(),
        },
        maybe,
    );
    let mut output = list("bool", &[&xs]);
    output.optional = true;
    plan.add(
        NodeKind::BinaryExpr {
            signature: ge_int(),
            left: optional,
            right: scan,
        },
        output,
    );
}

#[test]
#[should_panic(
    expected = "BinaryExprNode signature [PrimitiveType(\"int\"), PrimitiveType(\"int\")] does not take its operands"
)]
fn binary_expr_signature_takes_the_operands() {
    let (mut plan, xs, scan) = xs_plan();
    let floats = plan.add(NodeKind::Scan { key: "fs".into() }, list("float", &[&xs]));
    plan.add(
        NodeKind::BinaryExpr {
            signature: ge_int(),
            left: scan,
            right: floats,
        },
        list("bool", &[&xs]),
    );
}

#[test]
#[should_panic(expected = "BinaryExprNode output element is not its signature's result")]
fn binary_expr_output_is_the_signatures_result() {
    let (mut plan, xs, scan) = xs_plan();
    plan.add(
        NodeKind::BinaryExpr {
            signature: ge_int(),
            left: scan,
            right: scan,
        },
        list("int", &[&xs]),
    );
}

#[test]
#[should_panic(expected = "differ")]
fn binary_expr_operands_share_their_axes() {
    let (mut plan, xs, scan) = xs_plan();
    let one = literal(&mut plan, 1);
    plan.add(
        NodeKind::BinaryExpr {
            signature: ge_int(),
            left: scan,
            right: one,
        },
        list("bool", &[&xs]),
    );
}

#[test]
#[should_panic(expected = "BinaryExprNode output is not optional exactly where an operand is")]
fn binary_expr_output_optional_follows_the_operands() {
    let (mut plan, xs, scan) = xs_plan();
    let mut output = list("bool", &[&xs]);
    output.optional = true;
    plan.add(
        NodeKind::BinaryExpr {
            signature: ge_int(),
            left: scan,
            right: scan,
        },
        output,
    );
}

#[test]
#[should_panic(expected = "has no signature 5")]
fn an_op_signature_is_one_of_the_operators() {
    OpSignature::new(ge_op(), 5);
}

fn neg_op() -> OpSignature<crate::plan::functions::UnaryOp> {
    OpSignature::new(
        Arc::new(crate::plan::functions::UnaryOp::new(
            "-",
            vec![Signature {
                parameters: vec![prim("int")],
                result: prim("int"),
                kernel: |_| Ok(Value::Null),
            }],
        )),
        0,
    )
}

#[test]
fn unary_expr_builds() {
    let (mut plan, xs, scan) = xs_plan();
    plan.add(
        NodeKind::UnaryExpr {
            signature: neg_op(),
            operand: scan,
        },
        list("int", &[&xs]),
    );
}

#[test]
#[should_panic(expected = "UnaryExprNode output element is not its signature's result")]
fn unary_expr_output_is_the_signatures_result() {
    let (mut plan, xs, scan) = xs_plan();
    plan.add(
        NodeKind::UnaryExpr {
            signature: neg_op(),
            operand: scan,
        },
        list("text", &[&xs]),
    );
}

#[test]
#[should_panic(expected = "UnaryExprNode operand")]
fn unary_expr_keeps_the_operands_axes() {
    let (mut plan, _, scan) = xs_plan();
    plan.add(
        NodeKind::UnaryExpr {
            signature: neg_op(),
            operand: scan,
        },
        scalar("int"),
    );
}

#[test]
#[should_panic(expected = "UnaryExprNode output element optional differs from its operand's")]
fn unary_expr_keeps_the_operands_optional() {
    let (mut plan, xs, scan) = xs_plan();
    let mut output = list("int", &[&xs]);
    output.optional = true;
    plan.add(
        NodeKind::UnaryExpr {
            signature: neg_op(),
            operand: scan,
        },
        output,
    );
}

#[test]
#[should_panic(expected = "does not take its operand")]
fn unary_expr_signature_takes_the_operand() {
    let (mut plan, xs, _) = xs_plan();
    let texts = plan.add(NodeKind::Scan { key: "ts".into() }, list("text", &[&xs]));
    plan.add(
        NodeKind::UnaryExpr {
            signature: neg_op(),
            operand: texts,
        },
        list("int", &[&xs]),
    );
}

// --- Aggregate --------------------------------------------------------------------

fn signature(kind: AggKind, name: &'static str, element: &NqlType) -> AggregateSignature {
    TestAggregate::new(name, kind)
        .signature_for(element, &TestTypes::new())
        .unwrap()
}

#[test]
fn aggregate_builds_and_reports_its_context_depth() {
    let (mut plan, xs, scan) = xs_plan();
    let id = plan.add(
        NodeKind::Aggregate {
            signature: signature(AggKind::Count, "count", &scalar("int")),
            operand: scan,
        },
        scalar("int"),
    );
    assert_eq!(plan.context_depth(id), 0);
    // K = (xs,), folding a list of lists of ints with `single`: one list
    // per row of K, with a picked alignment.
    let inner = Alignment::catalog("xs.inner");
    let deeper = Alignment::catalog("xs.inner.deeper");
    let nested = plan.add(
        NodeKind::Scan { key: "n".into() },
        list("int", &[&xs, &inner, &deeper]),
    );
    // The folded list's element, relative to it: int @ (deeper,).
    let element = list("int", &[&deeper]);
    let picked = Alignment::minted(Minted::Picked);
    let sig = signature(AggKind::Single, "single", &element);
    let id = plan.add(
        NodeKind::Aggregate {
            signature: sig,
            operand: nested,
        },
        list("int", &[&xs, &picked]),
    );
    assert_eq!(plan.context_depth(id), 1);
}

#[test]
fn aggregate_context_depth_of_cardinalities() {
    let a = Alignment::catalog("a");
    let b = Alignment::catalog("b");
    let c = Alignment::catalog("c");
    assert_eq!(aggregate_context_depth(&[], &axes(&[&a])), 0);
    assert_eq!(aggregate_context_depth(&axes(&[&a]), &axes(&[&a, &b])), 1);
    assert_eq!(
        aggregate_context_depth(&axes(&[&a, &c]), &axes(&[&a, &b])),
        1
    );
    assert_eq!(
        aggregate_context_depth(&axes(&[&a, &b]), &axes(&[&a, &b])),
        2
    );
}

#[test]
#[should_panic(expected = "leaves nothing of operand")]
fn aggregate_folds_something() {
    let (mut plan, xs, _) = xs_plan();
    let scan = plan.add(NodeKind::Scan { key: "xs2".into() }, list("int", &[&xs]));
    plan.add(
        NodeKind::Aggregate {
            signature: signature(AggKind::Count, "count", &scalar("int")),
            operand: scan,
        },
        list("int", &[&xs]),
    );
}

#[test]
#[should_panic(expected = "AggregateNode folds an optional list")]
fn aggregate_folds_a_present_list() {
    let xs = Alignment::catalog("xs");
    let mut plan = Plan::new();
    let scan = plan.add(
        NodeKind::Scan { key: "xs".into() },
        with_optional_list("int", &xs),
    );
    plan.add(
        NodeKind::Aggregate {
            signature: signature(AggKind::Count, "count", &scalar("int")),
            operand: scan,
        },
        scalar("int"),
    );
}

#[test]
#[should_panic(expected = "AggregateNode signature is for")]
fn aggregate_signature_is_for_the_folded_elements() {
    let (mut plan, _, scan) = xs_plan();
    plan.add(
        NodeKind::Aggregate {
            signature: signature(AggKind::Count, "count", &scalar("text")),
            operand: scan,
        },
        scalar("int"),
    );
}

#[test]
#[should_panic(expected = "is not its signature's result")]
fn aggregate_output_is_the_signatures_result() {
    let (mut plan, _, scan) = xs_plan();
    plan.add(
        NodeKind::Aggregate {
            signature: signature(AggKind::Count, "count", &scalar("int")),
            operand: scan,
        },
        scalar("text"),
    );
}

#[test]
#[should_panic(expected = "AggregateNode list is not minted as picked")]
fn aggregate_lists_are_minted_as_picked() {
    let (mut plan, xs, _) = xs_plan();
    let inner = Alignment::catalog("xs.inner");
    let deeper = Alignment::catalog("xs.inner.deeper");
    let nested = plan.add(
        NodeKind::Scan { key: "n".into() },
        list("int", &[&xs, &inner, &deeper]),
    );
    let sig = signature(AggKind::Single, "single", &list("int", &[&deeper]));
    let wrong = Alignment::minted(Minted::Rows);
    plan.add(
        NodeKind::Aggregate {
            signature: sig,
            operand: nested,
        },
        list("int", &[&xs, &wrong]),
    );
}

#[test]
#[should_panic(expected = "AggregateNode output has an alignment that is neither")]
fn aggregate_output_alignments_are_the_operands_or_minted() {
    let (mut plan, xs, _) = xs_plan();
    let inner = Alignment::catalog("xs.inner");
    let deeper = Alignment::catalog("xs.inner.deeper");
    let deepest = Alignment::catalog("xs.inner.deeper.deepest");
    let nested = plan.add(
        NodeKind::Scan { key: "n".into() },
        list("int", &[&xs, &inner, &deeper, &deepest]),
    );
    // A signature whose result has an alignment the operand does not: the
    // output copies it, so the node itself does not change it, but it is
    // neither the operand's nor minted here.
    let foreign = Alignment::catalog("foreign");
    let other = Alignment::catalog("other");
    let sig = AggregateSignature {
        declared_by: TestAggregate::new("single", AggKind::Single),
        element: list("int", &[&deeper, &deepest]),
        result: list("int", &[&other, &foreign]),
        kernel: |_| Ok(Value::Null),
    };
    let picked = Alignment::minted(Minted::Picked);
    plan.add(
        NodeKind::Aggregate {
            signature: sig,
            operand: nested,
        },
        list("int", &[&xs, &picked, &foreign]),
    );
}

#[test]
#[should_panic(expected = "AggregateNode changes an alignment inside a first list")]
fn aggregate_keeps_the_alignments_inside_its_first_lists() {
    let (mut plan, xs, _) = xs_plan();
    let inner = Alignment::catalog("xs.inner");
    let deeper = Alignment::catalog("xs.inner.deeper");
    let deepest = Alignment::catalog("xs.inner.deeper.deepest");
    let nested = plan.add(
        NodeKind::Scan { key: "n".into() },
        list("int", &[&xs, &inner, &deeper, &deepest]),
    );
    let sig = signature(
        AggKind::Single,
        "single",
        &list("int", &[&deeper, &deepest]),
    );
    let picked = Alignment::minted(Minted::Picked);
    let foreign = Alignment::catalog("foreign");
    plan.add(
        NodeKind::Aggregate {
            signature: sig,
            operand: nested,
        },
        list("int", &[&xs, &picked, &foreign]),
    );
}

// --- Cast -------------------------------------------------------------------------

fn int_to_float() -> Conversion {
    TestTypes::new()
        .conversion(&prim("int"), &prim("float"))
        .unwrap()
}

#[test]
fn cast_builds() {
    let (mut plan, xs, scan) = xs_plan();
    plan.add(
        NodeKind::Cast {
            operand: scan,
            conversion: int_to_float(),
            cast_if: false,
        },
        list("float", &[&xs]),
    );
}

#[test]
#[should_panic(expected = "CastNode cast_if comes with explicit casts")]
fn cast_if_is_for_explicit_casts() {
    let (mut plan, xs, scan) = xs_plan();
    plan.add(
        NodeKind::Cast {
            operand: scan,
            conversion: int_to_float(),
            cast_if: true,
        },
        list("float", &[&xs]),
    );
}

#[test]
#[should_panic(expected = "CastNode conversion from int does not take its operand")]
fn cast_conversion_takes_the_operand() {
    let (mut plan, xs, _) = xs_plan();
    let floats = plan.add(NodeKind::Scan { key: "fs".into() }, list("float", &[&xs]));
    plan.add(
        NodeKind::Cast {
            operand: floats,
            conversion: int_to_float(),
            cast_if: false,
        },
        list("float", &[&xs]),
    );
}

#[test]
#[should_panic(expected = "CastNode conversion to float does not give its output")]
fn cast_conversion_gives_the_output() {
    let (mut plan, xs, scan) = xs_plan();
    plan.add(
        NodeKind::Cast {
            operand: scan,
            conversion: int_to_float(),
            cast_if: false,
        },
        list("text", &[&xs]),
    );
}

#[test]
#[should_panic(expected = "CastNode output")]
fn cast_keeps_the_operands_axes() {
    let (mut plan, _, scan) = xs_plan();
    plan.add(
        NodeKind::Cast {
            operand: scan,
            conversion: int_to_float(),
            cast_if: false,
        },
        scalar("float"),
    );
}

#[test]
#[should_panic(expected = "CastNode output is not optional exactly where its operand is")]
fn cast_keeps_the_operands_optional() {
    let (mut plan, xs, scan) = xs_plan();
    let mut output = list("float", &[&xs]);
    output.optional = true;
    plan.add(
        NodeKind::Cast {
            operand: scan,
            conversion: int_to_float(),
            cast_if: false,
        },
        output,
    );
}

// --- Coalesce ---------------------------------------------------------------------

#[test]
fn coalesce_builds() {
    let mut plan = Plan::new();
    let value = plan.add(
        NodeKind::Scan {
            key: "maybe".into(),
        },
        optional_scalar("int"),
    );
    let fallback = literal(&mut plan, 0);
    plan.add(NodeKind::Coalesce { value, fallback }, scalar("int"));
}

#[test]
#[should_panic(expected = "CoalesceNode value is not optional")]
fn coalesce_value_is_optional() {
    let mut plan = Plan::new();
    let value = literal(&mut plan, 1);
    let fallback = literal(&mut plan, 0);
    plan.add(NodeKind::Coalesce { value, fallback }, scalar("int"));
}

#[test]
#[should_panic(expected = "CoalesceNode output element optional differs from its fallback's")]
fn coalesce_output_optional_is_the_fallbacks() {
    let mut plan = Plan::new();
    let value = plan.add(
        NodeKind::Scan {
            key: "maybe".into(),
        },
        optional_scalar("int"),
    );
    let fallback = literal(&mut plan, 0);
    plan.add(
        NodeKind::Coalesce { value, fallback },
        optional_scalar("int"),
    );
}

#[test]
#[should_panic(expected = "CoalesceNode output element differs from its value's and fallback's")]
fn coalesce_sides_have_the_outputs_element() {
    let mut plan = Plan::new();
    let value = plan.add(
        NodeKind::Scan {
            key: "maybe".into(),
        },
        optional_scalar("int"),
    );
    let fallback = plan.add(
        NodeKind::Literal {
            value: Value::Text("a".into()),
        },
        scalar("text"),
    );
    plan.add(NodeKind::Coalesce { value, fallback }, scalar("int"));
}

#[test]
#[should_panic(expected = "CoalesceNode value, fallback and output differ in cardinality")]
fn coalesce_sides_share_the_outputs_cardinality() {
    let (mut plan, _, scan) = xs_plan();
    let value = plan.add(
        NodeKind::Scan {
            key: "maybe".into(),
        },
        optional_scalar("int"),
    );
    let _ = scan;
    let fallback = literal(&mut plan, 0);
    let xs = Alignment::catalog("other");
    plan.add(NodeKind::Coalesce { value, fallback }, list("int", &[&xs]));
}

// --- HasValue and AssertPresent --------------------------------------------------

#[test]
fn has_value_builds_at_every_depth() {
    let mut plan = Plan::new();
    let value = plan.add(
        NodeKind::Scan {
            key: "maybe".into(),
        },
        optional_scalar("int"),
    );
    plan.add(NodeKind::HasValue { operand: value }, scalar("bool"));
    let xs = Alignment::catalog("xs");
    let mut ty = list("int", &[&xs]);
    ty.optional = true;
    let elements = plan.add(
        NodeKind::Scan {
            key: "maybes".into(),
        },
        ty,
    );
    plan.add(
        NodeKind::HasValue { operand: elements },
        list("bool", &[&xs]),
    );
}

#[test]
#[should_panic(expected = "HasValueNode operand is not optional")]
fn has_value_operand_is_optional() {
    let mut plan = Plan::new();
    let value = literal(&mut plan, 1);
    plan.add(NodeKind::HasValue { operand: value }, scalar("bool"));
}

#[test]
#[should_panic(expected = "HasValueNode output is not bool")]
fn has_value_output_is_bool() {
    let mut plan = Plan::new();
    let value = plan.add(
        NodeKind::Scan {
            key: "maybe".into(),
        },
        optional_scalar("int"),
    );
    plan.add(NodeKind::HasValue { operand: value }, scalar("int"));
}

#[test]
#[should_panic(expected = "HasValueNode output is optional")]
fn has_value_output_is_present() {
    let mut plan = Plan::new();
    let value = plan.add(
        NodeKind::Scan {
            key: "maybe".into(),
        },
        optional_scalar("int"),
    );
    plan.add(
        NodeKind::HasValue { operand: value },
        optional_scalar("bool"),
    );
}

#[test]
#[should_panic(expected = "HasValueNode output is not at the operand's enclosing context")]
fn has_value_is_at_the_operands_context() {
    let xs = Alignment::catalog("xs");
    let ys = Alignment::catalog("ys");
    let mut plan = Plan::new();
    let mut ty = list("int", &[&xs]);
    ty.optional = true;
    let operand = plan.add(
        NodeKind::Scan {
            key: "maybes".into(),
        },
        ty,
    );
    plan.add(NodeKind::HasValue { operand }, list("bool", &[&ys]));
}

#[test]
fn assert_present_builds() {
    let mut plan = Plan::new();
    let value = plan.add(
        NodeKind::Scan {
            key: "maybe".into(),
        },
        optional_scalar("int"),
    );
    plan.add(
        NodeKind::AssertPresent {
            operand: value,
            depth: 0,
        },
        scalar("int"),
    );
}

#[test]
#[should_panic(expected = "AssertPresentNode depth 2 is past its operand's cardinality")]
fn assert_present_depth_is_within_the_cardinality() {
    let mut plan = Plan::new();
    let value = plan.add(
        NodeKind::Scan {
            key: "maybe".into(),
        },
        optional_scalar("int"),
    );
    plan.add(
        NodeKind::AssertPresent {
            operand: value,
            depth: 2,
        },
        scalar("int"),
    );
}

#[test]
#[should_panic(expected = "AssertPresentNode operand is not optional")]
fn assert_present_operand_is_optional() {
    let mut plan = Plan::new();
    let value = literal(&mut plan, 1);
    plan.add(
        NodeKind::AssertPresent {
            operand: value,
            depth: 0,
        },
        scalar("int"),
    );
}

#[test]
#[should_panic(expected = "AssertPresentNode output is not its operand made present")]
fn assert_present_output_is_the_operand_made_present() {
    let mut plan = Plan::new();
    let value = plan.add(
        NodeKind::Scan {
            key: "maybe".into(),
        },
        optional_scalar("int"),
    );
    plan.add(
        NodeKind::AssertPresent {
            operand: value,
            depth: 0,
        },
        optional_scalar("int"),
    );
}
