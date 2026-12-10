//! `TypeFormatter` and `format_lqp`.

use super::*;
use crate::plan::format::{format_lqp, TypeFormatter};
use crate::types::cardinality::Minted;

#[test]
fn type_formatter_writes_cardinality_optional_and_structs() {
    let a = Alignment::catalog("a");
    let b = Alignment::catalog("b");
    let mut f = TypeFormatter::new();
    assert_eq!(f.format(&scalar("int")), "int");
    assert_eq!(f.format(&optional_scalar("int")), "int?");
    assert_eq!(f.format(&list("int", &[&a])), "int @ (A,)");
    assert_eq!(f.format(&list("int", &[&a, &b])), "int @ (A, B)");
    // An optional list marks its axis; an optional element marks the element.
    let optional_list = NqlType::new(
        Element::primitive("int"),
        vec![Axis::new(a.clone(), true)],
        false,
    );
    assert_eq!(f.format(&optional_list), "int @ (A?,)");
    let list_of_optional_lists = NqlType::new(
        Element::primitive("int"),
        vec![Axis::new(a.clone(), false), Axis::new(b.clone(), true)],
        true,
    );
    assert_eq!(f.format(&list_of_optional_lists), "int? @ (A, B?)");
}

#[test]
fn type_formatter_names_alignments_outermost_first_then_fields() {
    let a = Alignment::catalog("a");
    let b = Alignment::catalog("b");
    let c = Alignment::catalog("c");
    // The struct's own axes are named before its fields'; a field's axes in
    // field order.
    let ty = strukt(
        &[
            ("x", list("int", &[&c])),
            ("y", list("text", &[&b])),
            ("n", optional_scalar("int")),
        ],
        axes(&[&a]),
    );
    let mut f = TypeFormatter::new();
    assert_eq!(
        f.format(&ty),
        "{x: int @ (B,), y: text @ (C,), n: int?} @ (A,)"
    );
    // An alignment keeps its name for the life of the formatter.
    assert_eq!(f.format(&list("int", &[&c, &a])), "int @ (B, A)");
}

#[test]
fn type_formatter_names_past_z() {
    let alignments: Vec<Alignment> = (0..28)
        .map(|i| Alignment::catalog(&format!("a{i}")))
        .collect();
    let refs: Vec<&Alignment> = alignments.iter().collect();
    let mut f = TypeFormatter::new();
    let text = f.format(&list("int", &refs));
    assert!(text.ends_with(", Y, Z, AA, AB)"), "{text}");
    let names = f.alignment_names(&axes(&refs));
    assert_eq!(names[0], "A");
    assert_eq!(names[25], "Z");
    assert_eq!(names[26], "AA");
    assert_eq!(names[27], "AB");
}

/// `all(students.cohort >= 2023)`, as test_aggregates.ambr has it.
#[test]
fn format_lqp_all_students_cohort() {
    let students = Alignment::catalog("students");
    let students_type = strukt(
        &[("name", scalar("text")), ("cohort", scalar("int"))],
        axes(&[&students]),
    );
    let mut plan = Plan::new();
    let scan = plan.add(
        NodeKind::Scan {
            key: "students".into(),
        },
        students_type,
    );
    let cohort = plan.add(
        NodeKind::FieldAccess {
            producer: scan,
            field_name: "cohort".into(),
        },
        list("int", &[&students]),
    );
    let literal = plan.add(
        NodeKind::Literal {
            value: Value::Int(2023),
        },
        scalar("int"),
    );
    let lifted = plan.add(
        NodeKind::Lift {
            producer: literal,
            donor: cohort,
            zip_depth: 0,
        },
        list("int", &[&students]),
    );
    let ge = plan.add(
        NodeKind::BinaryExpr {
            signature: ge_int(),
            left: cohort,
            right: lifted,
        },
        list("bool", &[&students]),
    );
    let all = TestAggregate::new("all", AggKind::All)
        .signature_for(&scalar("bool"), &TestTypes::new())
        .unwrap();
    let root = plan.add(
        NodeKind::Aggregate {
            signature: all,
            operand: ge,
        },
        scalar("bool"),
    );

    let mut formatter = TypeFormatter::new();
    let text = format_lqp(&plan, root, &mut formatter);
    let expected = "\
%0 = scan \"students\" : {name: text, cohort: int} @ (A,)
%1 = field_access %0 \"cohort\" : int @ (A,)
%2 = literal 2023 : int
%3 = lift %2 to %1 zip_depth 0 : int @ (A,)
%4 = binary_expr >= %1 %3 : bool @ (A,)
%5 = aggregate all %4 : bool
";
    assert_eq!(text, expected);
}

/// `[single([3]), 4]`, as test_aggregates.ambr has it.
#[test]
fn format_lqp_single_in_a_list_literal() {
    let mut plan = Plan::new();
    let three = plan.add(
        NodeKind::Literal {
            value: Value::Int(3),
        },
        scalar("int"),
    );
    let inner_alignment = Alignment::minted(Minted::Literal);
    let inner = plan.add(
        NodeKind::ListLiteral {
            elements: vec![three],
            depth: 0,
        },
        list("int", &[&inner_alignment]),
    );
    let single = TestAggregate::new("single", AggKind::Single)
        .signature_for(&scalar("int"), &TestTypes::new())
        .unwrap();
    let picked = plan.add(
        NodeKind::Aggregate {
            signature: single,
            operand: inner,
        },
        scalar("int"),
    );
    let four = plan.add(
        NodeKind::Literal {
            value: Value::Int(4),
        },
        scalar("int"),
    );
    let outer_alignment = Alignment::minted(Minted::Literal);
    let root = plan.add(
        NodeKind::ListLiteral {
            elements: vec![picked, four],
            depth: 0,
        },
        list("int", &[&outer_alignment]),
    );

    let mut formatter = TypeFormatter::new();
    let text = format_lqp(&plan, root, &mut formatter);
    let expected = "\
%0 = literal 3 : int
%1 = list_literal [%0] depth 0 : int @ (A,)
%2 = aggregate single %1 : int
%3 = literal 4 : int
%4 = list_literal [%2, %3] depth 0 : int @ (B,)
";
    assert_eq!(text, expected);
}

#[test]
fn format_lqp_emits_a_shared_node_once_and_skips_unreachable_nodes() {
    let a = Alignment::catalog("xs");
    let mut plan = Plan::new();
    let unused = plan.add(
        NodeKind::Literal {
            value: Value::Bool(true),
        },
        scalar("bool"),
    );
    let _ = unused;
    let scan = plan.add(NodeKind::Scan { key: "xs".into() }, list("int", &[&a]));
    let sum = plan.add(
        NodeKind::BinaryExpr {
            signature: ge_int(),
            left: scan,
            right: scan,
        },
        list("bool", &[&a]),
    );
    let mut formatter = TypeFormatter::new();
    let text = format_lqp(&plan, sum, &mut formatter);
    assert_eq!(
        text,
        "%0 = scan \"xs\" : int @ (A,)\n%1 = binary_expr >= %0 %0 : bool @ (A,)\n"
    );
}

#[test]
fn format_lqp_shares_alignment_names_with_the_formatter() {
    let a = Alignment::catalog("xs");
    let mut plan = Plan::new();
    let scan = plan.add(NodeKind::Scan { key: "xs".into() }, list("int", &[&a]));
    let mut formatter = TypeFormatter::new();
    // The type was formatted first: `xs` is already B.
    formatter.format(&list("int", &[&Alignment::catalog("other")]));
    let text = format_lqp(&plan, scan, &mut formatter);
    assert_eq!(text, "%0 = scan \"xs\" : int @ (B,)\n");
}

#[test]
fn format_lqp_literals_and_empty_projections() {
    let a = Alignment::catalog("xs");
    let mut plan = Plan::new();
    let scan = plan.add(NodeKind::Scan { key: "xs".into() }, list("int", &[&a]));
    let text_literal = plan.add(
        NodeKind::Literal {
            value: Value::Text("a\"b".into()),
        },
        scalar("text"),
    );
    let float_literal = plan.add(
        NodeKind::Literal {
            value: Value::Float(1.0),
        },
        scalar("float"),
    );
    let empty = plan.add(
        NodeKind::Projection {
            fields: vec![],
            input: Some(scan),
        },
        strukt(&[], axes(&[&a])),
    );
    let single = plan.add(
        NodeKind::Projection {
            fields: vec![("t".into(), text_literal), ("f".into(), float_literal)],
            input: None,
        },
        strukt(&[("t", scalar("text")), ("f", scalar("float"))], vec![]),
    );
    let mut formatter = TypeFormatter::new();
    assert_eq!(
        format_lqp(&plan, empty, &mut formatter),
        "%0 = scan \"xs\" : int @ (A,)\n%1 = projection from %0 {} : {} @ (A,)\n"
    );
    let mut formatter = TypeFormatter::new();
    assert_eq!(
        format_lqp(&plan, single, &mut formatter),
        "%0 = literal \"a\\\"b\" : text\n%1 = literal 1.0 : float\n\
         %2 = projection {t: %0, f: %1} : {t: text, f: float}\n"
    );
}

#[test]
fn format_lqp_cast_writes_its_target_type_before_its_own() {
    let a = Alignment::catalog("xs");
    let mut plan = Plan::new();
    let scan = plan.add(NodeKind::Scan { key: "xs".into() }, list("int", &[&a]));
    let types = TestTypes::new();
    let conversion = types.conversion(&prim("int"), &prim("float")).unwrap();
    let cast = plan.add(
        NodeKind::Cast {
            operand: scan,
            conversion,
            cast_if: false,
        },
        list("float", &[&a]),
    );
    let mut formatter = TypeFormatter::new();
    assert_eq!(
        format_lqp(&plan, cast, &mut formatter),
        "%0 = scan \"xs\" : int @ (A,)\n%1 = cast %0 to float : float @ (A,)\n"
    );
}

#[test]
fn format_lqp_a_deep_chain_does_not_recurse() {
    // 100k nodes deep: a recursive walk would overflow the stack.
    let mut plan = Plan::new();
    let mut node = plan.add(
        NodeKind::Literal {
            value: Value::Int(1),
        },
        scalar("int"),
    );
    for _ in 0..100_000 {
        node = plan.add(
            NodeKind::BinaryExpr {
                signature: ge_int_to_int(),
                left: node,
                right: node,
            },
            scalar("int"),
        );
    }
    let mut formatter = TypeFormatter::new();
    let text = format_lqp(&plan, node, &mut formatter);
    assert_eq!(text.lines().count(), 100_001);
}

fn ge_int_to_int() -> OpSignature<BinaryOp> {
    let op = std::sync::Arc::new(BinaryOp::new(
        "+",
        false,
        vec![binary_signature(["int", "int"], "int")],
    ));
    OpSignature::new(op, 0)
}
