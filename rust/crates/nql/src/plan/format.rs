//! The plan's text: one line per node (Python's `planner/lqp/format.py`).
//! Types are written by [`TypeFormatter`].

use std::collections::HashMap;

use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::plan::slots::post_order;
use crate::syntax::literal_text::format_literal;
use crate::types::type_text::TypeFormatter;
use crate::types::value::Scalar;

/// The plan below `root` as SSA-style text: one node per line, in
/// [`post_order`], shared nodes written once and referred to by `%N`
/// elsewhere. Pass the `type_formatter` to share its alignment names with
/// other output.
pub fn format_lqp(plan: &Plan, root: NodeId, type_formatter: &mut TypeFormatter) -> String {
    let mut numbers: HashMap<NodeId, usize> = HashMap::new();
    let mut text = String::new();
    for (number, id) in post_order(plan, root).into_iter().enumerate() {
        // The alignments of a node's own type are named as its line is written,
        // after those of the lines above.
        let expression = format_expression(plan, id, &numbers, type_formatter);
        let output_type = type_formatter.format(plan.output_type(id));
        text.push_str(&format!("%{number} = {expression} : {output_type}\n"));
        numbers.insert(id, number);
    }
    text
}

/// What node `id` computes, referring to its children by their `numbers`.
fn format_expression(
    plan: &Plan,
    id: NodeId,
    numbers: &HashMap<NodeId, usize>,
    type_formatter: &mut TypeFormatter,
) -> String {
    let number = |child: &NodeId| format!("%{}", numbers[child]);
    let list = |children: &[NodeId]| {
        let written: Vec<String> = children.iter().map(number).collect();
        written.join(", ")
    };
    match plan.kind(id) {
        NodeKind::Literal { value } => format!("literal {}", format_literal(value)),
        NodeKind::Scan { key } => {
            let key = Scalar::Text(key.as_str().into());
            format!("scan {}", format_literal(&key))
        }
        NodeKind::Struct { fields } => {
            let written: Vec<String> = fields
                .iter()
                .map(|(name, child)| format!("{name}: {}", number(child)))
                .collect();
            format!("struct {{{}}}", written.join(", "))
        }
        NodeKind::Projection {
            input,
            value,
            depth,
        } => format!(
            "projection {} over {} depth {depth}",
            number(value),
            number(input)
        ),
        NodeKind::ListLiteral { elements, depth } => {
            format!("list_literal [{}] depth {depth}", list(elements))
        }
        NodeKind::FieldAccess {
            producer,
            field_name,
        } => format!("field_access {} \"{field_name}\"", number(producer)),
        NodeKind::Lift {
            producer,
            donor,
            zip_depth,
            depth,
        } => format!(
            "lift {} to {} zip_depth {zip_depth} depth {depth}",
            number(producer),
            number(donor)
        ),
        NodeKind::Filter { input, predicate } => {
            format!("filter {} by {}", number(input), number(predicate))
        }
        NodeKind::GroupBy { input, key } => {
            format!("group {} by {}", number(input), number(key))
        }
        NodeKind::Flatten { input } => format!("flatten {}", number(input)),
        NodeKind::Function {
            signature,
            arguments,
        } => format!("function {} ({})", signature.name(), list(arguments)),
        NodeKind::Aggregate { signature, operand } => {
            let name = signature.declared_by.name();
            format!("aggregate {name} {}", number(operand))
        }
        NodeKind::Cast { operand, .. } => {
            let target = type_formatter.format(plan.output_type(id).element());
            format!("cast {} to {target}", number(operand))
        }
        NodeKind::Coalesce { value, fallback } => {
            format!("coalesce {} {}", number(value), number(fallback))
        }
        NodeKind::HasValue { operand } => format!("has_value {}", number(operand)),
        NodeKind::AssertPresent { operand, depth } => {
            format!("assert_present {} depth {depth}", number(operand))
        }
    }
}

/// Each plan is built by hand and compared with the text a snapshot of
/// `python/tests/planner/snapshot` has for its query, apart from `scan "..."`,
/// which Python writes with single quotes.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::catalog::TypeCatalog;
    use crate::plan::functions::ScalarSignature;
    use crate::plan::test_support::{
        TestAggregate, TestTypes, add_scan, add_struct, aggregate_signature, axis, bool_type,
        float_type, int_type, lists, literal, optional, optional_axis, plus, prim, scalar_op,
        signature, struct_of, text_type,
    };
    use crate::types::alignment::{Alignment, Minted, Origin};
    use crate::types::cardinality::Axis;
    use crate::types::nql_type::{Kind, NqlType, PrimitiveType};
    use crate::types::value::{TypeValue, TypeValueKind};

    fn minted(minted: Minted) -> Axis {
        Axis {
            alignment: Alignment::new(Origin::Minted(minted)),
            optional: false,
        }
    }

    fn text(plan: &Plan, root: NodeId) -> String {
        format_lqp(plan, root, &mut TypeFormatter::default())
    }

    fn cast_to_float(plan: &mut Plan, operand: NodeId, output_type: NqlType) -> NodeId {
        let source = plan.output_type(operand).element_kind().to_kind();
        let Kind::Primitive(source) = source else {
            panic!("a cast of a struct");
        };
        let conversion = TestTypes::new()
            .conversion(&source, &prim("float"))
            .expect("declared");
        let kind = NodeKind::Cast {
            operand,
            conversion,
            cast_if: false,
        };
        plan.add(kind, output_type)
    }

    fn call(
        plan: &mut Plan,
        signature: ScalarSignature,
        arguments: &[NodeId],
        output_type: NqlType,
    ) -> NodeId {
        let kind = NodeKind::Function {
            signature,
            arguments: arguments.to_vec(),
        };
        plan.add(kind, output_type)
    }

    /// `rows.{f, g: f + 1}`, test_optional_steps.ambr.
    #[test]
    fn a_struct_projection_with_a_lift() {
        let a = axis("rows");
        let mut plan = Plan::new();
        let row = struct_of(&[("f", int_type())]);
        let rows = add_scan(&mut plan, "rows", lists(optional(row.clone()), &[&a]));
        let present = plan.add(
            NodeKind::AssertPresent {
                operand: rows,
                depth: 1,
            },
            lists(row, &[&a]),
        );
        let ints = lists(int_type(), &[&a]);
        let f = plan.add(
            NodeKind::FieldAccess {
                producer: present,
                field_name: "f".into(),
            },
            ints.clone(),
        );
        let one = literal(&mut plan, 1);
        let lifted = plan.add(
            NodeKind::Lift {
                producer: one,
                donor: rows,
                zip_depth: 0,
                depth: 1,
            },
            ints.clone(),
        );
        let sum = call(
            &mut plan,
            ScalarSignature::new(plus(), 0),
            &[f, lifted],
            ints,
        );
        let fields = struct_of(&[("f", int_type()), ("g", int_type())]);
        let built = add_struct(
            &mut plan,
            &[("f", f), ("g", sum)],
            lists(fields.clone(), &[&a]),
        );
        let root = plan.add(
            NodeKind::Projection {
                input: rows,
                value: built,
                depth: 1,
            },
            lists(optional(fields), &[&a]),
        );

        let expected = "\
%0 = scan \"rows\" : {f: int}? @ (A,)
%1 = assert_present %0 depth 1 : {f: int} @ (A,)
%2 = field_access %1 \"f\" : int @ (A,)
%3 = literal 1 : int
%4 = lift %3 to %0 zip_depth 0 depth 1 : int @ (A,)
%5 = function + (%2, %4) : int @ (A,)
%6 = struct {f: %2, g: %5} : {f: int, g: int} @ (A,)
%7 = projection %6 over %0 depth 1 : {f: int, g: int}? @ (A,)
";
        assert_eq!(text(&plan, root), expected);
    }

    /// `avg(ys)`, test_optional.ambr.
    #[test]
    fn a_cast_and_an_aggregate_of_an_optional_list() {
        let maybe = optional_axis(&axis("ys"));
        let mut plan = Plan::new();
        let ys = add_scan(&mut plan, "ys", lists(int_type(), &[&maybe]));
        let floats = cast_to_float(&mut plan, ys, lists(float_type(), &[&maybe]));
        let root = plan.add(
            NodeKind::Aggregate {
                signature: aggregate_signature(TestAggregate::Avg, &float_type()),
                operand: floats,
            },
            optional(float_type()),
        );

        let expected = "\
%0 = scan \"ys\" : int @ (A?,)
%1 = cast %0 to float : float @ (A?,)
%2 = aggregate avg %1 : float?
";
        assert_eq!(text(&plan, root), expected);
    }

    /// `zs.(count(ys))`, test_optional.ambr.
    #[test]
    fn a_value_projection_of_an_aggregate() {
        let ys_axis = optional_axis(&axis("ys"));
        let zs_axis = optional_axis(&axis("zs"));
        let mut plan = Plan::new();
        let ys = add_scan(&mut plan, "ys", lists(int_type(), &[&ys_axis]));
        let zs = add_scan(&mut plan, "zs", lists(int_type(), &[&zs_axis]));
        let lifted = plan.add(
            NodeKind::Lift {
                producer: ys,
                donor: zs,
                zip_depth: 0,
                depth: 1,
            },
            lists(int_type(), &[&zs_axis, &ys_axis]),
        );
        let counts = lists(optional(int_type()), &[&zs_axis]);
        let count = plan.add(
            NodeKind::Aggregate {
                signature: aggregate_signature(TestAggregate::Count, &int_type()),
                operand: lifted,
            },
            counts.clone(),
        );
        let root = plan.add(
            NodeKind::Projection {
                input: zs,
                value: count,
                depth: 1,
            },
            counts,
        );

        // The text's `ys` is named first: it is the first node.
        let expected = "\
%0 = scan \"ys\" : int @ (A?,)
%1 = scan \"zs\" : int @ (B?,)
%2 = lift %0 to %1 zip_depth 0 depth 1 : int @ (B?, A?)
%3 = aggregate count %2 : int? @ (B?,)
%4 = projection %3 over %1 depth 1 : int? @ (B?,)
";
        assert_eq!(text(&plan, root), expected);
    }

    /// `xss.(it * 0.5)`, test_casts.ambr.
    #[test]
    fn lifts_with_a_zip_depth() {
        let (a, b) = (axis("xss"), axis("xss.it"));
        let mut plan = Plan::new();
        let xss = add_scan(&mut plan, "xss", lists(int_type(), &[&a, &b]));
        let floats = lists(float_type(), &[&a, &b]);
        let cast = cast_to_float(&mut plan, xss, floats.clone());
        let half = plan.add(
            NodeKind::Literal {
                value: Scalar::Float(0.5),
            },
            float_type(),
        );
        let once = plan.add(
            NodeKind::Lift {
                producer: half,
                donor: xss,
                zip_depth: 0,
                depth: 1,
            },
            lists(float_type(), &[&a]),
        );
        let twice = plan.add(
            NodeKind::Lift {
                producer: once,
                donor: cast,
                zip_depth: 1,
                depth: 2,
            },
            floats.clone(),
        );
        let times = scalar_op("*", vec![signature(&["float", "float"], "float")]);
        let product = call(
            &mut plan,
            ScalarSignature::new(times, 0),
            &[cast, twice],
            floats.clone(),
        );
        let root = plan.add(
            NodeKind::Projection {
                input: xss,
                value: product,
                depth: 1,
            },
            floats,
        );

        let expected = "\
%0 = scan \"xss\" : int @ (A, B)
%1 = cast %0 to float : float @ (A, B)
%2 = literal 0.5 : float
%3 = lift %2 to %0 zip_depth 0 depth 1 : float @ (A,)
%4 = lift %3 to %1 zip_depth 1 depth 2 : float @ (A, B)
%5 = function * (%1, %4) : float @ (A, B)
%6 = projection %5 over %0 depth 1 : float @ (A, B)
";
        assert_eq!(text(&plan, root), expected);
    }

    #[test]
    fn the_other_nodes() {
        let a = axis("rows");
        let (rows_axis, groups, values) = (
            minted(Minted::Rows),
            minted(Minted::Groups),
            minted(Minted::Value),
        );
        let mut plan = Plan::new();
        let row = struct_of(&[("k", optional(int_type()))]);
        let rows = add_scan(&mut plan, "rows", lists(row, &[&a]));
        let k = plan.add(
            NodeKind::FieldAccess {
                producer: rows,
                field_name: "k".into(),
            },
            lists(optional(int_type()), &[&a]),
        );
        let has = plan.add(NodeKind::HasValue { operand: k }, lists(bool_type(), &[&a]));
        let kept_type = lists(struct_of(&[("k", optional(int_type()))]), &[&rows_axis]);
        let kept = plan.add(
            NodeKind::Filter {
                input: rows,
                predicate: has,
            },
            kept_type,
        );
        let key = struct_of(&[]);
        let key_type = lists(key.clone(), &[&rows_axis]);
        let (empty, empty_type) = NodeKind::empty_struct();
        let empty = plan.add(empty, empty_type);
        let keys = plan.add(
            NodeKind::Lift {
                producer: empty,
                donor: kept,
                zip_depth: 0,
                depth: 1,
            },
            key_type,
        );
        let value = lists(struct_of(&[("k", optional(int_type()))]), &[&values]);
        let group = plan.add(
            NodeKind::GroupBy {
                input: kept,
                key: keys,
            },
            lists(struct_of(&[("key", key), ("value", value)]), &[&groups]),
        );

        let expected = "\
%0 = scan \"rows\" : {k: int?} @ (A,)
%1 = field_access %0 \"k\" : int? @ (A,)
%2 = has_value %1 : bool @ (A,)
%3 = filter %0 by %2 : {k: int?} @ (B,)
%4 = struct {} : {}
%5 = lift %4 to %3 zip_depth 0 depth 1 : {} @ (B,)
%6 = group %3 by %5 : {key: {}, value: {k: int?} @ (D,)} @ (C,)
";
        assert_eq!(text(&plan, group), expected);
    }

    #[test]
    fn a_list_literal_a_flatten_and_a_coalesce() {
        let mut plan = Plan::new();
        let (inner, literal_axis, flat) =
            (axis("xs"), minted(Minted::Literal), minted(Minted::Rows));
        let xs = add_scan(&mut plan, "xs", lists(optional(int_type()), &[&inner]));
        let nested = lists(
            optional(int_type()),
            &[&literal_axis, &minted(Minted::Literal)],
        );
        let list = plan.add(
            NodeKind::ListLiteral {
                elements: vec![xs],
                depth: 0,
            },
            nested,
        );
        let flattened = plan.add(
            NodeKind::Flatten { input: list },
            lists(optional(int_type()), &[&flat]),
        );
        let zero = literal(&mut plan, 0);
        let zeros = plan.add(
            NodeKind::Lift {
                producer: zero,
                donor: flattened,
                zip_depth: 0,
                depth: 1,
            },
            lists(int_type(), &[&flat]),
        );
        let root = plan.add(
            NodeKind::Coalesce {
                value: flattened,
                fallback: zeros,
            },
            lists(int_type(), &[&flat]),
        );

        let expected = "\
%0 = scan \"xs\" : int? @ (A,)
%1 = list_literal [%0] depth 0 : int? @ (B, C)
%2 = flatten %1 : int? @ (D,)
%3 = literal 0 : int
%4 = lift %3 to %2 zip_depth 0 depth 1 : int @ (D,)
%5 = coalesce %2 %4 : int @ (D,)
";
        assert_eq!(text(&plan, root), expected);
    }

    #[test]
    fn literals_are_written_as_a_query_writes_them() {
        let mut plan = Plan::new();
        let type_type = NqlType {
            kind: Kind::Primitive(PrimitiveType::Type),
            optional: false,
        };
        let int = TypeValue {
            kind: TypeValueKind::Primitive(prim("int")),
            optional: true,
        };
        let cases = [
            (Scalar::Text("a\"b".into()), text_type()),
            (Scalar::Float(1.0), float_type()),
            (Scalar::Bool(true), bool_type()),
            (Scalar::Type(int), type_type),
        ];
        let ids = cases.map(|(value, of)| plan.add(NodeKind::Literal { value }, of));
        let fields: Vec<(&str, NodeId)> = ["t", "f", "b", "y"].into_iter().zip(ids).collect();
        let types: Vec<(&str, NqlType)> = fields
            .iter()
            .map(|&(name, id)| (name, plan.output_type(id).clone()))
            .collect();
        let root = add_struct(&mut plan, &fields, struct_of(&types));

        let expected = "\
%0 = literal \"a\\\"b\" : text
%1 = literal 1.0 : float
%2 = literal true : bool
%3 = literal int? : type
%4 = struct {t: %0, f: %1, b: %2, y: %3} : {t: text, f: float, b: bool, y: type}
";
        assert_eq!(text(&plan, root), expected);
    }

    #[test]
    fn alignment_names_are_shared_with_the_formatter() {
        let mut plan = Plan::new();
        let xs = add_scan(&mut plan, "xs", lists(int_type(), &[&axis("xs")]));
        let mut formatter = TypeFormatter::default();
        formatter.format(&lists(int_type(), &[&axis("other")]));

        let written = format_lqp(&plan, xs, &mut formatter);

        assert_eq!(written, "%0 = scan \"xs\" : int @ (B,)\n");
    }

    #[test]
    fn a_deep_chain_is_written_without_recursion() {
        let mut plan = Plan::new();
        let mut node = literal(&mut plan, 1);
        for _ in 0..100_000 {
            node = call(
                &mut plan,
                ScalarSignature::new(plus(), 0),
                &[node, node],
                int_type(),
            );
        }

        assert_eq!(text(&plan, node).lines().count(), 100_001);
    }
}
