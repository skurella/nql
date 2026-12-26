//! Tests of the executor: what the corpus cannot show (values JSON does not
//! hold, empty and null lists at several depths) on a small catalog, and the
//! helpers. The corpus is run by `nql conformance`.

use std::sync::Arc;

use super::*;
use crate::plan::builder::Builder;
use crate::plan::catalog::SchemaCatalog;
use crate::plan::functions::ScalarSignature;
use crate::plan::node::Plan;
use crate::stdlib::function_catalog;
use crate::stdlib::types::type_catalog;
use crate::syntax::parser::parse;
use crate::types::cardinality::Alignment;
use crate::types::element::{FieldDef, PrimitiveType};
use crate::types::ty::NqlType;

fn int(n: i64) -> Value {
    Value::Int(n)
}

fn list(items: Vec<Value>) -> Value {
    Value::List(items)
}

fn ints(items: &[i64]) -> Value {
    list(items.iter().map(|n| int(*n)).collect())
}

fn strukt(fields: Vec<Value>) -> Value {
    Value::Struct(fields)
}

fn error(message: &str) -> Value {
    Value::Error(Arc::from(message))
}

fn scalar(name: &str) -> NqlType {
    NqlType::new(PrimitiveType::new(name), false)
}

fn list_of(item: NqlType) -> NqlType {
    NqlType::list(Alignment::catalog("t"), item, false)
}

fn optional_list_of(item: NqlType) -> NqlType {
    NqlType::list(Alignment::catalog("t"), item, true)
}

fn struct_of(fields: Vec<(&str, NqlType)>) -> NqlType {
    let fields = fields
        .into_iter()
        .map(|(name, ty)| FieldDef::new(name, ty))
        .collect();
    NqlType::structure(fields, false)
}

fn t_catalog() -> SchemaCatalog {
    let mut c = SchemaCatalog::new();
    c.register("zero", scalar("int"), int(0));
    c.register("xs", list_of(scalar("int")), ints(&[3, 0, 2]));
    c.register("empty", list_of(scalar("int")), ints(&[]));
    c.register(
        "cube",
        list_of(list_of(list_of(scalar("int")))),
        list(vec![
            list(vec![ints(&[1]), ints(&[])]),
            list(vec![]),
            list(vec![ints(&[2, 3])]),
        ]),
    );
    c.register(
        "nested",
        list_of(optional_list_of(scalar("int"))),
        list(vec![ints(&[1, 2]), Value::Null, ints(&[])]),
    );
    let floats = [0.0, -0.0, 1.5, 0.0, f64::NAN, f64::NAN, -0.0];
    c.register(
        "rows",
        list_of(struct_of(vec![
            ("k", scalar("float")),
            ("i", scalar("int")),
        ])),
        list(
            floats
                .iter()
                .enumerate()
                .map(|(i, k)| strukt(vec![Value::Float(*k), int(i as i64)]))
                .collect(),
        ),
    );
    c
}

/// The result of `source` on `t_catalog` as compact JSON, or the error
/// message, with every node's value checked against its type.
fn run(source: &str) -> Result<String, String> {
    let catalog = t_catalog();
    let ast = parse(source).expect("the query parses");
    let built = Builder::new(&catalog, &function_catalog(), &type_catalog())
        .build(&ast)
        .unwrap_or_else(|error| panic!("{source}: {error}"));
    match describe_result_checked(&built.plan, built.root, &catalog) {
        ("result", json) => Ok(compact(&json)),
        (_, message) => Err(message),
    }
}

/// `json` without the whitespace; the tests' texts hold none.
fn compact(json: &str) -> String {
    json.chars().filter(|c| !c.is_whitespace()).collect()
}

#[test]
fn lifts_flattens_and_filters_keep_rows_of_different_sizes() {
    for (source, expected) in [
        (
            "cube.(c => c.(r => r.(it + 10)))",
            "[[[11],[]],[],[[12,13]]]",
        ),
        ("flatten(cube)", "[1,2,3]"),
        ("cube.(flatten(it))", "[[1],[],[2,3]]"),
        ("flatten(nested)", "[1,2]"),
        ("xs[false]", "[]"),
        ("cube[count(it) > 1]", "[[[1],[]]]"),
        ("xs.{}", "[{},{},{}]"),
        ("empty.{}", "[]"),
        ("sum(empty)", "0"),
        ("min(empty)", "null"),
        ("max(empty)", "null"),
        ("avg(empty)", "null"),
        ("count(cube)", "3"),
    ] {
        assert_eq!(run(source), Ok(expected.to_string()), "{source}");
    }
}

#[test]
fn group_keys_treat_zero_and_negative_zero_alike() {
    // The group shows the first key seen: 0.0, not -0.0; NaNs are one group.
    assert_eq!(
        run("group(rows, by: {k})").unwrap(),
        "[{\"k\":0.0,\"value\":[{\"i\":0},{\"i\":1},{\"i\":3},{\"i\":6}]},\
         {\"k\":1.5,\"value\":[{\"i\":2}]},\
         {\"k\":NaN,\"value\":[{\"i\":4},{\"i\":5}]}]"
    );
}

#[test]
fn an_error_is_raised_only_if_the_result_holds_it() {
    assert_eq!(run("xs.(10 // it)"), Err("division by zero".to_string()));
    assert_eq!(run("count(xs.(10 // it))"), Ok("3".to_string()));
    assert_eq!(
        run("{a: 10 // zero, b: 10 % zero}"),
        Err("division by zero".to_string())
    );
    assert_eq!(
        run("{b: 10 % zero, a: 10 // zero}"),
        Err("modulo by zero".to_string())
    );
    assert_eq!(run("{a: 10 // zero, b: zero}.b"), Ok("0".to_string()));
}

#[test]
fn result_json_is_pythons_with_types_as_text() {
    let catalog = t_catalog();
    let ast = parse("{t: list(int?), x: xs}").unwrap();
    let built = Builder::new(&catalog, &function_catalog(), &type_catalog())
        .build(&ast)
        .unwrap();
    // python3: json.dumps(..., indent=2, sort_keys=True)
    assert_eq!(
        describe_result(&built.plan, built.root, &catalog),
        (
            "result",
            "{\n  \"t\": \"list(int?)\",\n  \"x\": [\n    3,\n    0,\n    2\n  ]\n}".to_string()
        )
    );
}

#[test]
fn empty_containers_and_non_finite_floats() {
    let float_list = list_of(scalar("float"));
    let value = list(vec![
        Value::Float(f64::INFINITY),
        Value::Float(f64::NEG_INFINITY),
        Value::Float(f64::NAN),
        Value::Float(1e16),
        Value::Float(1.5e-7),
    ]);
    assert_eq!(
        format_result_json(&value, &float_list),
        "[\n  Infinity,\n  -Infinity,\n  NaN,\n  1e+16,\n  1.5e-07\n]"
    );
    let empty_struct = struct_of(vec![]);
    assert_eq!(format_result_json(&strukt(vec![]), &empty_struct), "{}");
    let nested = list_of(optional_list_of(scalar("int")));
    let value = list(vec![list(vec![]), Value::Null, ints(&[1])]);
    assert_eq!(
        format_result_json(&value, &nested),
        "[\n  [],\n  null,\n  [\n    1\n  ]\n]"
    );
}

#[test]
fn struct_keys_sort_by_code_point() {
    let ty = struct_of(vec![
        ("b", scalar("int")),
        ("B", scalar("int")),
        ("é", scalar("int")),
        ("a_", scalar("int")),
        ("a", scalar("int")),
    ]);
    let value = strukt(vec![int(1), int(2), int(3), int(4), int(5)]);
    // python3: json.dumps({"b":1,"B":2,"é":3,"a_":4,"a":5}, indent=2, sort_keys=True)
    assert_eq!(
        format_result_json(&value, &ty),
        "{\n  \"B\": 2,\n  \"a\": 5,\n  \"a_\": 4,\n  \"b\": 1,\n  \"\\u00e9\": 3\n}"
    );
}

#[test]
fn group_rows_with_error_values() {
    let key = |n: i64| strukt(vec![int(n)]);
    let row = |n: i64| strukt(vec![int(n), int(n * 10)]);
    // An error row joins its key's group as it is.
    let rows = list(vec![row(1), error("row"), row(3)]);
    let keys = list(vec![key(1), key(1), key(3)]);
    assert_eq!(
        group_rows(&rows, &keys, &[1]),
        list(vec![
            strukt(vec![
                key(1),
                list(vec![strukt(vec![int(10)]), error("row")])
            ]),
            strukt(vec![key(3), list(vec![strukt(vec![int(30)])])]),
        ])
    );
    // An error anywhere in the keys is the result.
    let keys = list(vec![key(1), strukt(vec![error("key")]), key(3)]);
    assert_eq!(group_rows(&rows, &keys, &[1]), error("key"));
    // A rows or keys list that is an error as a whole is the result, the
    // rows' first.
    assert_eq!(
        group_rows(&error("rows"), &error("keys"), &[]),
        error("rows")
    );
    assert_eq!(group_rows(&rows, &error("keys"), &[]), error("keys"));
    // No rows, no groups.
    assert_eq!(group_rows(&list(vec![]), &list(vec![]), &[]), list(vec![]));
}

#[test]
fn concatenate_axes_with_error_values() {
    // A nested list that is an error value makes the whole result that error.
    let value = list(vec![ints(&[1]), error("inner"), ints(&[2])]);
    assert_eq!(concatenate_axes(&value, 2), error("inner"));
    // An error as the whole list is the result, at any depth.
    assert_eq!(concatenate_axes(&error("all"), 1), error("all"));
    assert_eq!(concatenate_axes(&error("all"), 3), error("all"));
    // Three levels, with a null and an empty list in between.
    let value = list(vec![
        list(vec![ints(&[1, 2]), Value::Null]),
        list(vec![]),
        list(vec![ints(&[])]),
    ]);
    assert_eq!(concatenate_axes(&value, 3), ints(&[1, 2]));
    assert_eq!(
        concatenate_axes(&value, 2),
        list(vec![ints(&[1, 2]), Value::Null, ints(&[])])
    );
    assert_eq!(concatenate_axes(&value, 1), value);
    // An error element inside the last list is kept as an element.
    let value = list(vec![list(vec![int(1), error("e")])]);
    assert_eq!(concatenate_axes(&value, 2), list(vec![int(1), error("e")]));
}

#[test]
fn first_error_walks_struct_fields_then_list_elements() {
    let value = strukt(vec![list(vec![int(1), error("second")]), error("third")]);
    assert_eq!(
        first_error(&value).map(|m| m.to_string()),
        Some("second".to_string())
    );
    assert_eq!(first_error(&ints(&[1, 2])), None);
}

#[test]
fn a_cast_fails_as_a_whole_value() {
    let target = list_of(scalar("int"));
    let value = list(vec![int(1), Value::Null]);
    let message = "'int' is not optional, but found null";
    assert_eq!(cast_whole(&value, None, &target, false), error(message));
    assert_eq!(cast_whole(&value, None, &target, true), Value::Null);
    // Without a conversion an error value inside is kept.
    let value = list(vec![int(1), error("e")]);
    assert_eq!(cast_whole(&value, None, &target, true), value);
}

#[test]
fn unreachable_nodes_are_not_evaluated() {
    let catalog = t_catalog();
    let mut plan = Plan::new();
    let xs = plan.add(
        NodeKind::Scan {
            key: "xs".into(),
            request: Default::default(),
        },
        catalog.get_type("xs").unwrap().clone(),
    );
    // A scan of a name the catalog lacks, never read.
    plan.add(
        NodeKind::Scan {
            key: "missing".into(),
            request: Default::default(),
        },
        scalar("int"),
    );
    assert_eq!(
        Executor::new(&catalog).execute(&plan, xs),
        Ok(ints(&[3, 0, 2]))
    );
    assert_eq!(post_order(&plan, xs), vec![xs]);
}

#[test]
fn a_known_node_is_not_executed() {
    let catalog = t_catalog();
    let mut plan = Plan::new();
    // A scan of a name the catalog lacks, whose value is given.
    let missing = plan.add(
        NodeKind::Scan {
            key: "missing".into(),
            request: Default::default(),
        },
        scalar("int"),
    );
    let known = HashMap::from([(missing, int(5))]);
    assert_eq!(
        Executor::new(&catalog)
            .with_known(known)
            .execute(&plan, missing),
        Ok(int(5))
    );
}

#[test]
fn post_order_of_a_long_chain_does_not_overflow_the_stack() {
    let mut plan = Plan::new();
    let mut node = plan.add(NodeKind::Literal { value: int(0) }, scalar("int"));
    let plus = function_catalog()
        .function("+")
        .and_then(crate::plan::functions::Function::as_scalar)
        .expect("+");
    let one = plan.add(NodeKind::Literal { value: int(1) }, scalar("int"));
    for _ in 0..100_000 {
        node = plan.add(
            NodeKind::Function {
                signature: ScalarSignature::new(plus.clone(), 0),
                arguments: vec![node, one],
            },
            scalar("int"),
        );
    }
    assert_eq!(post_order(&plan, node).len(), 100_002);
    let catalog = SchemaCatalog::new();
    assert_eq!(
        Executor::new(&catalog).execute(&plan, node),
        Ok(int(100_000))
    );
}

#[test]
fn apply_per_row_walks_lists_in_parallel_and_stops_at_null_and_error() {
    let pair = |row: &[&Value]| list(vec![row[0].clone(), row[1].clone()]);
    let a = ints(&[1, 2]);
    let b = ints(&[3, 4]);
    // Depth 0 calls the function on the values as they are.
    assert_eq!(
        apply_per_row(0, &[&a, &b], false, &mut |row| pair(row)),
        list(vec![ints(&[1, 2]), ints(&[3, 4])])
    );
    // Depth 1 pairs the elements.
    assert_eq!(
        apply_per_row(1, &[&a, &b], false, &mut |row| pair(row)),
        list(vec![ints(&[1, 3]), ints(&[2, 4])])
    );
    // An error beats a null, and either beats the rows.
    assert_eq!(
        apply_per_row(1, &[&Value::Null, &error("e")], false, &mut |row| pair(row)),
        error("e")
    );
    assert_eq!(
        apply_per_row(1, &[&a, &Value::Null], false, &mut |row| pair(row)),
        Value::Null
    );
    // Skipping, a null row gives null without a call.
    assert_eq!(
        apply_per_row(0, &[&a, &Value::Null], true, &mut |row| pair(row)),
        Value::Null
    );
    // Deeper: a null inner list gives null there only.
    let nested = list(vec![ints(&[1]), Value::Null, ints(&[])]);
    let other = list(vec![ints(&[5]), ints(&[6]), ints(&[])]);
    assert_eq!(
        apply_per_row(2, &[&nested, &other], false, &mut |row| pair(row)),
        list(vec![list(vec![ints(&[1, 5])]), Value::Null, list(vec![])])
    );
}
