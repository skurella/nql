//! A plan in which what does not depend on the row is computed once, alone
//! and with its filters run as matches, gives what the plan as built gives:
//! the same type and result, whole and batch by batch.

mod rewrites;
mod support;

use std::collections::HashSet;
use std::time::Instant;

use nql::exec::Executor;
use nql::optimize::{lifted_out, matches};
use nql::package::prelude::*;
use nql::plan::builder::Built;
use nql::plan::catalog::SchemaCatalog;
use nql::plan::format::{format_lqp, TypeFormatter};
use nql::plan::node::{NodeId, NodeKind, Plan};
use nql::plan::slots::post_order;
use nql::session::Session;
use nql::types::ty::{cardinality_of, list_depth};
use rewrites::*;
use support::{Log, Mode, Rows};

/// `built` with what it can computed once, and then with matches too. With
/// `errors` in the source, a match beside a filter drops rows whose key is one
/// before it is read (matches.rs), so there the two are not compared.
fn check(
    catalog: &SchemaCatalog,
    query: &str,
    errors: bool,
    differences: &mut Vec<String>,
) -> (Built, usize) {
    let built = build(catalog, query).unwrap_or_else(|e| panic!("{query}: {e}"));
    let mut rewritten = build(catalog, query).expect("built before");
    rewritten.rewrite(lifted_out(&rewritten.plan, rewritten.root));
    let text = |built: &Built| format_lqp(&built.plan, built.root, &mut TypeFormatter::new());

    // Nothing is left to move.
    let again = lifted_out(&rewritten.plan, rewritten.root);
    let once = text(&rewritten);
    let twice = format_lqp(&again.plan, again.root, &mut TypeFormatter::new());
    assert_eq!(once, twice, "{query}");

    let found = difference(catalog, &built, (&rewritten.plan, rewritten.root));
    differences.extend(found.map(|d| format!("{query}\n{d}")));
    minted_once(&rewritten.plan, rewritten.root, query);
    rewritten.rewrite(matches(&rewritten.plan, rewritten.root));
    let matched = match_count(&rewritten.plan, rewritten.root);
    minted_once(&rewritten.plan, rewritten.root, query);
    if !(errors && matched > 0 && query.contains(" and ")) {
        let found = difference(catalog, &built, (&rewritten.plan, rewritten.root));
        differences.extend(found.map(|d| format!("{query} (matched)\n{d}")));
    }
    (rewritten, matched)
}

/// Each filter's rows are minted by one node.
fn minted_once(plan: &Plan, root: NodeId, query: &str) {
    let mut minted = HashSet::new();
    for id in post_order(plan, root) {
        if let NodeKind::Filter { predicate, .. } = plan.kind(id) {
            let filtered = list_depth(plan.ty(*predicate)) - 1;
            let alignment = cardinality_of(plan.ty(id))[filtered].alignment.clone();
            assert!(
                minted.insert(alignment),
                "{query}: filters share an alignment"
            );
        }
    }
}

/// Values in a context where `c` is a customer.
const VALUES: &[&str] = &[
    "sum(orders.total)",
    "orders.{total, share: total / sum(orders.total)}",
    "orders[(total = max(orders.total)) ?? false].total",
    "count(orders[total > 3])",
    "count(orders[who = \"a\"]) + c.id",
    "orders[total > c.id].total",
    "orders.(total + c.id)",
    "orders.(total * 2 + count(orders))",
    "max(orders.total) ?? 0",
    "has_value(min(orders.total))",
    "sum(orders.total)::float + c.x",
    "{a: count(orders), b: max(orders.total), c: c.id}",
    "[1, 2, count(orders)]",
    "[c.id, count(orders)]",
    "distinct(orders.who)",
    "sort(orders, by: {total: desc(total)}).who",
    "sort(orders, by: {total})[:2].total",
    "orders[:1].total",
    "union_all(orders.total, c.own.id)",
    "flatten(orders.items).qty",
    "sum(flatten(orders.items).qty) + c.id",
    "count(orders.items)",
    "orders.{n: count(items), m: sum(items.qty)}",
    "group(orders, by: {who}).{who, n: count(value), s: sum(value.total)}",
    "group(orders, by: {customer_id}, into: {n: count(it)})",
    "10 // (count(orders) - 6)",
    "10 // (count(orders) - count(orders))",
    "orders.(10 // (total - 5))",
    "count(c.own) + sum(c.payments.amount)",
    "c.own.(id + sum(orders.total))",
    "c.payments.(amount / sum(c.payments.amount))",
    "c.payments[amount > count(orders) + 90]",
    "c.name | split(it, \"a\")",
    "c.k!",
    "c.k ?? count(orders)",
    "sum(orders[customer_id = c.id].total)",
    "sum(orders[customer_id = c.id and total > sum(orders.total) / 9].total)",
    "count(orders[((k = c.k) ?? false) and total > 3])",
    "group(orders, by: {customer_id})[customer_id = c.id].value.total",
    "sort(orders, by: {total: desc(total)})[customer_id = c.id].total",
    "(orders.{customer_id, double: total * 2})[customer_id = c.id].double",
    "flatten(orders.items)[sku = c.id].qty",
    "orders[total > 3][customer_id = c.id].total",
    "orders[customer_id = c.id][(total > avg(orders.total)) ?? false].total",
];

/// Contexts in which `c` is a customer and `E` is evaluated.
const CONTEXTS: &[&str] = &[
    "customers.(c => E)",
    "customers.{c: it, v: c.(E)}",
    "customers[id > 100].(c => E)",
    "customers.{id, z: customers.(c => E)}",
    "customers.{id, z: customers.{w: customers.(c => E)}}",
    "customers.(c => c.own.(E))",
    "customers.(c => c.own.(o => {e: E, o: o.id + c.id}))",
    "customers.(c => c.payments.(p => {e: E, p: p.amount}))",
    "orders.(o => customers.(c => E))",
];

fn generated(catalog: &SchemaCatalog, errors: bool) {
    let (mut compared, mut matched) = (0, 0);
    let mut differences = Vec::new();
    for value in VALUES {
        for context in CONTEXTS {
            let query = context.replace('E', value);
            let (_, matches) = check(catalog, &query, errors, &mut differences);
            compared += 1;
            matched += usize::from(matches > 0);
        }
    }
    println!("compared {compared}, with a match {matched}");
    assert_none(differences);
}

#[test]
fn generated_queries_give_the_same() {
    generated(&shop(false, false), false);
}

#[test]
fn generated_queries_give_the_same_over_empty_lists() {
    generated(&shop(true, false), false);
}

#[test]
fn generated_queries_give_the_same_with_error_values() {
    generated(&shop(false, true), true);
}

/// The levels of each aggregate the plan reads: 0 is computed once, 1 once per
/// row of one list.
fn aggregate_depths(plan: &Plan, root: NodeId) -> Vec<usize> {
    post_order(plan, root)
        .into_iter()
        .filter(|&id| matches!(plan.kind(id), NodeKind::Aggregate { .. }))
        .map(|id| list_depth(plan.ty(id)))
        .collect()
}

#[test]
fn what_does_not_depend_on_a_row_is_computed_once() {
    // Each query, the levels of its aggregates, and its matches.
    let queries: [(&str, &[usize], usize); 17] = [
        ("orders.{who, share: total / sum(orders.total)}", &[0], 0),
        ("orders[(total = max(orders.total)) ?? false]", &[0], 0),
        (
            "customers.(c => c.{id, open: count(orders[who = \"a\"])})",
            &[0],
            0,
        ),
        (
            "customers.{id, z: customers.{w: orders.(total / sum(orders.total))}}",
            &[0],
            0,
        ),
        // Once per customer, whatever is read inside their rows.
        (
            "customers.(c => c.own.(o => o.id + sum(c.payments.amount)))",
            &[1],
            0,
        ),
        (
            "customers.(c => c.payments.(p => p.amount + count(orders[who = c.name])))",
            &[1],
            1,
        ),
        (
            "customers.(c => orders.(o => o.total + sum(c.own.id) + count(orders)))",
            &[1, 0],
            0,
        ),
        // Per order, whatever customer it is read for.
        ("customers.(c => orders.{n: count(items) + c.id})", &[1], 0),
        // Written inside the context, made once, then matched.
        (
            "customers.(c => group(orders, by: {customer_id})[customer_id = c.id].value.total)",
            &[],
            1,
        ),
        (
            "customers.(c => (orders.{customer_id, double: total * 2})[customer_id = c.id])",
            &[],
            1,
        ),
        (
            "customers.(c => flatten(orders.items)[sku = c.id].qty)",
            &[],
            1,
        ),
        (
            "customers.(c => sort(orders, by: {total})[customer_id = c.id].total)",
            &[],
            1,
        ),
        (
            "customers.(c => orders[total > 3][customer_id = c.id])",
            &[],
            1,
        ),
        (
            "customers.(c => orders[customer_id = c.id and total > sum(orders.total) / 9])",
            &[0],
            1,
        ),
        // A list used whole in each row of the output is still repeated.
        ("customers.(c => {all: orders, n: count(orders)})", &[0], 0),
        ("customers.(c => sort(orders, by: {total}))", &[], 0),
        (
            "customers.(c => orders[customer_id = c.id].{total, share: total / sum(orders.total)})",
            &[0],
            1,
        ),
    ];
    for errors in [false, true] {
        let catalog = shop(false, errors);
        let mut differences = Vec::new();
        for (query, depths, matched) in queries {
            let (rewritten, found) = check(&catalog, query, errors, &mut differences);
            let aggregates = aggregate_depths(&rewritten.plan, rewritten.root);
            let text = format_lqp(&rewritten.plan, rewritten.root, &mut TypeFormatter::new());
            assert_eq!(aggregates, depths, "{query}\n{text}");
            assert_eq!(found, matched, "{query}\n{text}");
        }
        assert_none(differences);
    }
}

#[test]
fn every_corpus_query_gives_the_same() {
    let catalogs = nql::stdlib::corpus::load_catalogs(CORPUS);
    let (mut compared, mut moved, mut matched) = (0, 0, Vec::new());
    let mut differences = Vec::new();
    for (name, query) in corpus_queries() {
        let catalog = &catalogs[&name];
        let Ok(built) = build(catalog, &query) else {
            continue;
        };
        let (rewritten, matches) = check(catalog, &query, false, &mut differences);
        let text = |built: &Built| format_lqp(&built.plan, built.root, &mut TypeFormatter::new());
        compared += 1;
        moved += usize::from(text(&built) != text(&rewritten));
        if matches > 0 {
            matched.push(format!("{name}: {query}"));
        }
    }
    println!(
        "compared {compared}, rewritten {moved}, matched {}:\n{}",
        matched.len(),
        matched.join("\n")
    );
    assert_none(differences);
}

/// `cargo test --release -p nql --test lifting -- --ignored --nocapture`.
#[test]
#[ignore = "a timing"]
fn computing_once_is_faster() {
    let order = record(
        "order",
        vec![field("customer_id", int()), field("total", int())],
    );
    for query in [
        "o.{customer_id, share: total / sum(o.total)}",
        "o[(total = max(o.total)) ?? false]",
    ] {
        for rows in [1_000, 4_000, 100_000] {
            let mut catalog = SchemaCatalog::new();
            let values = (0..rows).map(|i| row(vec![Int(i), Int(i % 100)])).collect();
            register(&mut catalog, "o", &order, values);
            let built = build(&catalog, query).unwrap();
            let rewritten = lifted_out(&built.plan, built.root);
            let run = |plan: &Plan, root| {
                let start = Instant::now();
                let value = Executor::new(&catalog).execute(plan, root).unwrap();
                (start.elapsed(), value)
            };
            let (after, found) = run(&rewritten.plan, rewritten.root);
            // As built, 100,000 rows hold 10,000,000,000 values.
            let before = (rows <= 4_000).then(|| {
                let (before, expected) = run(&built.plan, built.root);
                assert!(expected == found);
                before
            });
            println!("{rows} rows, {query}: before {before:?}, after {after:?}");
        }
    }
}

/// What the order of the rewrites in a session is for: an aggregate written
/// inside a row is asked of its reader.
#[test]
fn a_session_pushes_down_what_it_computes_once() {
    let order = record(
        "order",
        vec![field("customer_id", int()), field("total", int())],
    );
    let rows = |values: &[i64]| -> Vec<Value> {
        let order = |&i: &i64| row(vec![Int(i), Int(i * 10)]);
        values.iter().map(order).collect()
    };
    let query = "customers.{customer_id, n: count(orders)}";
    let mut results = Vec::new();
    for lifts_out in [true, false] {
        let log = Log::default();
        let ty = list(order.ty());
        let mut session = Session::new();
        for (name, values) in [("customers", rows(&[1, 2])), ("orders", rows(&[1, 1, 2]))] {
            let reader = Rows::new(name, &ty, values, Mode::Honest, &log);
            session.bind(name, Source::new(ty.clone(), reader));
        }
        if !lifts_out {
            session = session.without_lifting_out();
        }
        results.push(session.prepare(query).unwrap().run().unwrap());
        let counted = log
            .reads()
            .iter()
            .any(|(name, _, request)| name == "orders" && request.aggregate.is_some());
        assert_eq!(counted, lifts_out, "{:?}", log.reads());
    }
    assert!(results[0] == results[1]);
}
