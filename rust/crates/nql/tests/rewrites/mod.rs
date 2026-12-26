//! What the tests of the rewrites share: a catalog with keys, lists of many
//! sizes and error values, and the comparison of a rewritten plan with the plan
//! as built: the same type and result, whole and batch by batch.

#![allow(dead_code)]

use nql::exec::stream::RowBatches;
use nql::exec::{describe_result_checked, format_result_json, Executor};
use nql::package::prelude::*;
use nql::plan::builder::{Builder, Built};
use nql::plan::catalog::SchemaCatalog;
use nql::plan::format::{format_lqp, TypeFormatter};
use nql::plan::node::{NodeId, NodeKind, Plan};
use nql::plan::slots::post_order;
use nql::types::ty::NqlType;

pub const CORPUS: &str = include_str!("../../../../corpus/corpus.json");

pub fn int() -> NqlType {
    nql::package::primitive(&PrimitiveType::new("int"))
}

pub fn float() -> NqlType {
    nql::package::primitive(&PrimitiveType::new("float"))
}

pub fn text() -> NqlType {
    nql::package::primitive(&PrimitiveType::new("text"))
}

pub fn row(values: Vec<Value>) -> Value {
    Value::Struct(values)
}

pub fn t(text: &str) -> Value {
    Value::Text(text.into())
}

pub use Value::{Float, Int, Null};

pub fn many(items: Vec<Value>) -> Value {
    Value::List(items)
}

pub fn bad(message: &str) -> Value {
    Value::Error(message.into())
}

pub fn register(
    catalog: &mut SchemaCatalog,
    name: &str,
    record: &nql::package::Record,
    rows: Vec<Value>,
) {
    let ty = list(record.ty());
    catalog.register(name, ty, many(rows));
}

/// Customers with orders and payments of their own, of different numbers, and
/// orders of all of them. `errors` puts error values in some keys.
pub fn shop(empty: bool, errors: bool) -> SchemaCatalog {
    let order = record("own_order", vec![field("id", int()), field("total", int())]);
    let payment = record(
        "payment",
        vec![field("order_id", int()), field("amount", int())],
    );
    let customer = record(
        "customer",
        vec![
            field("id", int()),
            field("name", text()),
            field("k", optional(int())),
            field("x", float()),
            field("own", list(order.ty())),
            field("payments", list(payment.ty())),
        ],
    );
    let item = record("item", vec![field("sku", int()), field("qty", int())]);
    let sale = record(
        "sale",
        vec![
            field("customer_id", int()),
            field("k", optional(int())),
            field("f", float()),
            field("total", int()),
            field("who", text()),
            field("items", list(item.ty())),
        ],
    );

    let own = |ids: &[i64]| many(ids.iter().map(|&i| row(vec![Int(i), Int(i * 7)])).collect());
    let pays = |ids: &[i64]| {
        many(
            ids.iter()
                .map(|&i| row(vec![Int(i), Int(i + 100)]))
                .collect(),
        )
    };
    let mut customers = vec![
        row(vec![
            Int(1),
            t("a"),
            Int(1),
            Float(1.0),
            own(&[1, 2, 3]),
            pays(&[2, 1, 2, 9]),
        ]),
        row(vec![
            Int(2),
            t("b"),
            Null,
            Float(f64::NAN),
            own(&[]),
            pays(&[1]),
        ]),
        row(vec![
            Int(3),
            t("c"),
            Int(2),
            Float(3.0),
            own(&[4]),
            pays(&[]),
        ]),
        row(vec![
            Int(4),
            t("a"),
            Int(9),
            Float(-0.0),
            own(&[2, 2]),
            pays(&[2, 2, 3]),
        ]),
    ];
    let items = |n: i64| many((0..n).map(|i| row(vec![Int(i), Int(i + 1)])).collect());
    let sale_of = |id: Value, k: Value, f: f64, total: i64, who: &str, n: i64| {
        row(vec![id, k, Float(f), Int(total), t(who), items(n)])
    };
    let mut sales = vec![
        sale_of(Int(1), Int(1), 1.0, 5, "a", 2),
        sale_of(Int(2), Null, 2.0, 20, "b", 0),
        sale_of(Int(1), Int(2), f64::NAN, 30, "a", 1),
        sale_of(Int(3), Int(9), 0.0, 8, "c", 3),
        sale_of(Int(9), Int(1), 3.0, 40, "z", 0),
        sale_of(Int(3), Null, 4.5, 2, "c", 1),
    ];
    if errors {
        sales.push(sale_of(
            bad("bad customer_id"),
            bad("bad k"),
            1.0,
            1,
            "a",
            0,
        ));
        customers.push(row(vec![
            bad("bad id"),
            t("d"),
            Int(3),
            Float(1.0),
            own(&[1]),
            pays(&[1]),
        ]));
    }
    if empty {
        customers.clear();
        sales.clear();
    }
    let mut catalog = SchemaCatalog::new();
    register(&mut catalog, "customers", &customer, customers);
    register(&mut catalog, "orders", &sale, sales);
    catalog
}

pub fn build(catalog: &SchemaCatalog, query: &str) -> std::result::Result<Built, String> {
    let ast = nql::syntax::parser::parse(query).map_err(|e| format!("{e:?}"))?;
    let functions = nql::stdlib::function_catalog();
    let types = nql::stdlib::types::type_catalog();
    let builder = Builder::new(catalog, &functions, &types);
    builder.build(&ast).map_err(|e| format!("{e:?}"))
}

pub fn match_count(plan: &Plan, root: NodeId) -> usize {
    post_order(plan, root)
        .into_iter()
        .filter(|&id| matches!(plan.kind(id), NodeKind::Match { .. }))
        .count()
}

pub fn type_text(plan: &Plan, root: NodeId) -> String {
    TypeFormatter::new().format(plan.ty(root))
}

pub fn batched(catalog: &SchemaCatalog, plan: &Plan, root: NodeId) -> (&'static str, String) {
    let mut all = Vec::new();
    for batch in RowBatches::new(Executor::new(catalog), plan, root) {
        match batch {
            Ok(batch) => all.extend(batch),
            Err(error) => return ("execution error", error.0),
        }
    }
    let ty = plan.ty(root);
    let value = match ty.kind {
        nql::types::element::Kind::List(_) => Value::List(all),
        _ => all.pop().expect("one value"),
    };
    ("result", format_result_json(&value, ty))
}

/// What differs between the plan as built and as rewritten to `plan`, if
/// anything.
pub fn difference(
    catalog: &SchemaCatalog,
    built: &Built,
    (plan, root): (&Plan, NodeId),
) -> Option<String> {
    let expected = describe_result_checked(&built.plan, built.root, catalog);
    let found = describe_result_checked(plan, root, catalog);
    let (kind, mut text) = batched(catalog, plan, root);
    // Batches give a list that is null as one of no rows.
    if (expected.1.as_str(), text.as_str()) == ("null", "[]") {
        text = "null".to_string();
    }
    // Where a run fails, batches may meet another error first.
    let batches = match expected.0 {
        "result" => (kind, &text) == (expected.0, &expected.1),
        _ => kind == expected.0,
    };
    let types = type_text(&built.plan, built.root) == type_text(plan, root);
    if found == expected && batches && types {
        return None;
    }
    Some(format!(
        "{}{}expected {expected:?}\nfound {found:?}\nbatches {kind} {text}\n",
        format_lqp(&built.plan, built.root, &mut TypeFormatter::new()),
        format_lqp(plan, root, &mut TypeFormatter::new()),
    ))
}

pub fn assert_none(differences: Vec<String>) {
    assert!(
        differences.is_empty(),
        "{} differ:\n{}",
        differences.len(),
        differences[..differences.len().min(5)].join("\n\n")
    );
}

/// Every query of the corpus, with the name of its catalog.
pub fn corpus_queries() -> Vec<(String, String)> {
    let corpus: serde_json::Value = serde_json::from_str(CORPUS).unwrap();
    let text = |value: &serde_json::Value| value.as_str().unwrap().to_string();
    let mut queries = Vec::new();
    for family in corpus["families"].as_array().unwrap() {
        for query in family["queries"].as_array().unwrap() {
            queries.push((text(&family["catalog"]), text(query)));
        }
    }
    for (name, pairs) in corpus["equivalences"].as_object().unwrap() {
        let catalog = text(&corpus["equivalence_catalogs"][name]);
        let pairs = pairs.as_array().unwrap().iter();
        for query in pairs.flat_map(|pair| pair.as_array().unwrap()) {
            queries.push((catalog.clone(), text(query)));
        }
    }
    queries
}
