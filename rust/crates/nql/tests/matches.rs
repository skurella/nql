//! A plan with filters by equality run as matches, and one with links read as
//! matches, give what the plan as built gives: the same type and result, whole
//! and batch by batch.

mod support;

use std::time::Instant;

use nql::exec::stream::RowBatches;
use nql::exec::{describe_result, describe_result_checked, format_result_json, Executor};
use nql::optimize::{links_as_matches, matches, Rewritten};
use nql::package::prelude::*;
use nql::plan::builder::{Builder, Built};
use nql::plan::catalog::SchemaCatalog;
use nql::plan::format::{format_lqp, TypeFormatter};
use nql::plan::node::{NodeId, NodeKind, Plan};
use nql::plan::slots::post_order;
use nql::session::{Session, Step};
use nql::types::ty::NqlType;
use support::{Log, Mode, Rows};

const CORPUS: &str = include_str!("../../../corpus/corpus.json");

fn int() -> NqlType {
    nql::package::primitive(&PrimitiveType::new("int"))
}

fn float() -> NqlType {
    nql::package::primitive(&PrimitiveType::new("float"))
}

fn text() -> NqlType {
    nql::package::primitive(&PrimitiveType::new("text"))
}

fn row(values: Vec<Value>) -> Value {
    Value::Struct(values)
}

fn t(text: &str) -> Value {
    Value::Text(text.into())
}

use Value::{Float, Int, Null};

fn many(items: Vec<Value>) -> Value {
    Value::List(items)
}

fn bad(message: &str) -> Value {
    Value::Error(message.into())
}

fn register(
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
fn shop(empty: bool, errors: bool) -> SchemaCatalog {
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

fn build(catalog: &SchemaCatalog, query: &str) -> std::result::Result<Built, String> {
    let ast = nql::syntax::parser::parse(query).map_err(|e| format!("{e:?}"))?;
    let functions = nql::stdlib::function_catalog();
    let types = nql::stdlib::types::type_catalog();
    let builder = Builder::new(catalog, &functions, &types);
    builder.build(&ast).map_err(|e| format!("{e:?}"))
}

fn match_count(plan: &Plan, root: NodeId) -> usize {
    post_order(plan, root)
        .into_iter()
        .filter(|&id| matches!(plan.kind(id), NodeKind::Match { .. }))
        .count()
}

fn type_text(plan: &Plan, root: NodeId) -> String {
    TypeFormatter::new().format(plan.ty(root))
}

fn batched(catalog: &SchemaCatalog, plan: &Plan, root: NodeId) -> (&'static str, String) {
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

/// What differs between the plan as built and as `rewritten`, if anything.
fn difference(catalog: &SchemaCatalog, built: &Built, rewritten: &Rewritten) -> Option<String> {
    let expected = describe_result_checked(&built.plan, built.root, catalog);
    let (plan, root) = (&rewritten.plan, rewritten.root);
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

fn assert_none(differences: Vec<String>) {
    assert!(
        differences.is_empty(),
        "{} differ:\n{}",
        differences.len(),
        differences[..differences.len().min(5)].join("\n\n")
    );
}

/// Predicates on `orders` in a context where `c` is a customer, and how many
/// matches each makes: with no error values, and `keys` where some keys are.
const PREDICATES: &[(&str, usize)] = &[
    ("customer_id = c.id", 1),
    ("c.id = customer_id", 1),
    ("customer_id = c.id and total > 10", 1),
    ("total > c.id and customer_id = c.id and total < 30", 1),
    ("customer_id = c.id and who = c.name", 1),
    ("who = c.name", 1),
    ("who = c.name and c.id > 1", 1),
    ("(k = c.k) ?? false", 1),
    ("(k = c.id) ?? false", 1),
    ("((k = c.k) ?? false) and customer_id = c.id", 1),
    ("f = c.x", 1),
    ("f = c.id", 1),
    ("customer_id = c.x", 1),
    ("f + 1.0 = c.x + 1.0", 1),
    ("customer_id + 1 = c.id + 1", 1),
    ("customer_id = c.id + 1", 1),
    ("10 // (customer_id - 2) = c.id", 1),
    ("customer_id = 10 // (c.id - 3)", 1),
    ("10 // (customer_id - 2) = 10 // (c.id - 3)", 1),
    ("10 // (customer_id - 2) = c.id and who = c.name", 1),
    ("customer_id = c.id and total > 100 // (c.id - 2)", 1),
    // A key that can fail beside another conjunct is left to the filter.
    ("customer_id + 1 = c.id + 1 and total > 10", 0),
    ("10 // (customer_id - 2) = c.id and total > 10", 0),
    ("customer_id + 1 = c.id + 1 and who = c.name", 1),
    ("customer_id = count(c.own)", 1),
    ("customer_id = c.id and count(items) > 0", 1),
    ("customer_id = c.id and count(items[qty > 1]) > c.id - 1", 1),
    ("customer_id = c.id and sum(items.(qty + c.id)) > 2", 1),
    ("customer_id = c.id and count(items[sku = c.id]) = 0", 1),
    ("count(items) = c.id", 1),
    // Not of one side each.
    ("customer_id = 1", 0),
    ("c.id = 1", 0),
    ("customer_id + c.id = 4", 0),
    ("customer_id != c.id", 0),
    ("customer_id = c.id or total > 30", 0),
    ("total > c.id", 0),
    ("customer_id = total", 0),
];

/// Lists a filter `F` of the orders may be read through.
const READS: &[&str] = &[
    "F",
    "count(F)",
    "sum(F.total)",
    "max(F.total)",
    "F.total",
    "F.{total, t: total + c.id, who, name: c.name}",
    "F[total > 4].customer_id",
    "F.items.qty",
    "F.{n: count(items), inner: {total}}",
    "F[0]",
    "sort(F, by: {total: desc(total)})",
];

/// Contexts in which `c` is a customer and `E` is evaluated.
const CONTEXTS: &[&str] = &[
    "customers.{c: it, v: c.(E)}",
    "customers.(c => E)",
    "customers[id > 1].(c => E)",
    "customers.{id, z: customers.(c => E)}",
    "customers.{id, z: customers.{w: customers.(c => E)}}",
    "customers.(c => {a: E, b: name})",
    "customers.(c => c.own.(E))",
];

fn correlated(catalog: &SchemaCatalog, errors: bool) {
    let (mut compared, mut fired, mut failed) = (0, 0, 0);
    let mut differences = Vec::new();
    for (predicate, count) in PREDICATES {
        for target in ["orders", "orders[total > 3]"] {
            for read in READS {
                for context in CONTEXTS {
                    let filter = format!("{target}[{predicate}]");
                    let query = context.replace('E', &read.replace('F', &filter));
                    let built = match build(catalog, &query) {
                        Ok(built) => built,
                        Err(error) => panic!("{query}: {error}"),
                    };
                    let rewritten = matches(&built.plan, built.root);
                    let found = match_count(&rewritten.plan, rewritten.root);
                    assert_eq!(found, *count, "{query}");
                    compared += 1;
                    fired += usize::from(found > 0);
                    let result = describe_result(&built.plan, built.root, catalog);
                    failed += usize::from(result.0 != "result");
                    // With error values in the source, a filter beside a key
                    // drops rows whose key is one before it is read.
                    let masked = errors && predicate.contains(" and ");
                    if !masked {
                        let difference = difference(catalog, &built, &rewritten);
                        differences.extend(difference.map(|d| format!("{query}\n{d}")));
                    }
                }
            }
        }
    }
    println!("compared {compared}, matched {fired}, failing {failed}");
    assert_none(differences);
}

#[test]
fn correlated_filters_give_the_same_as_matches() {
    correlated(&shop(false, false), false);
}

#[test]
fn matches_of_empty_lists_give_the_same() {
    correlated(&shop(true, false), false);
}

#[test]
fn matches_of_keys_that_are_error_values_give_the_same() {
    correlated(&shop(false, true), true);
}

#[test]
fn hand_written_queries_give_the_same_as_matches() {
    let queries = [
        // Paired with the customer's row: its payments beside its orders.
        ("customers.{c: it, x: c.own.{o: it, p: c.payments[order_id = o.id]}}", 1),
        ("customers.{name, x: own.{id, paid: sum(payments[order_id = id].amount)}}", 1),
        ("customers.(c => c.own.(o => c.payments[order_id = o.id and amount > c.id].amount))", 1),
        ("customers.(c => c.own.(o => c.payments[order_id = o.id]).amount)", 1),
        ("customers.{x: own.{id, y: own.(payments[order_id = id])}}", 1),
        ("customers.(c => c.own.(o => c.own.(p => c.payments[order_id = p.id and amount > o.id])))", 1),
        ("customers.(c => c.own.(o => orders[customer_id = o.id and who = c.name].total))", 1),
        // The second list of what is repeated: left as a filter.
        ("customers.(c => orders.(o => o.items[qty = c.id]))", 0),
        ("customers.(c => orders.(o => c.payments[order_id = o.customer_id].amount))", 1),
        // A match inside a match, and two side by side.
        ("customers.(c => orders[customer_id = c.id].(o => orders[who = o.who and total > o.total]))", 2),
        ("customers.(c => {a: orders[customer_id = c.id], b: orders[who = c.name]})", 2),
        ("customers.(c => orders[customer_id = c.id][total = c.id * 5])", 1),
        // A target computed per row is not a repeated list, so it stays a
        // filter; computed once, outside, it is one.
        ("customers.(c => group(orders, by: {customer_id})[customer_id = c.id].value.total)", 0),
        ("customers.(c => (orders.{customer_id, double: total * 2})[customer_id = c.id])", 0),
        ("customers.(c => flatten(orders.items)[sku = c.id].qty)", 0),
        ("customers.(c => sort(orders, by: {total})[customer_id = c.id].total)", 0),
        ("{g: group(orders, by: {customer_id})}.(s => customers.(c => s.g[customer_id = c.id].value.total))", 1),
        ("{p: orders.{customer_id, double: total * 2}}.(s => customers.(c => s.p[customer_id = c.id]))", 1),
        ("{i: flatten(orders.items)}.(s => customers.(c => s.i[sku = c.id].qty))", 1),
        ("{s: sort(orders, by: {total})}.(s => customers.(c => s.s[customer_id = c.id].total))", 1),
        ("{f: orders[total > 3]}.(s => customers.(c => s.f[customer_id = c.id].total))", 1),
        ("customers.{id, top: sort(orders[customer_id = id], by: {total: desc(total)})[:1].total}", 1),
        // A key of an outer value, not of the donor's element.
        ("{n: 1}.(g => customers.(c => orders[customer_id = c.id and total > g.n]))", 1),
        ("{n: 1}.(g => customers.(c => orders[customer_id = g.n]))", 1),
        ("customers.(c => orders[customer_id = count(customers)])", 1),
    ];
    let mut differences = Vec::new();
    for errors in [false, true] {
        let catalog = shop(false, errors);
        for (query, count) in queries {
            let built = build(&catalog, query).unwrap_or_else(|e| panic!("{query}: {e}"));
            let rewritten = matches(&built.plan, built.root);
            assert_eq!(
                match_count(&rewritten.plan, rewritten.root),
                count,
                "{query}"
            );
            if !(errors && query.contains(" and ")) {
                let difference = difference(&catalog, &built, &rewritten);
                differences.extend(difference.map(|d| format!("{query}\n{d}")));
            }
        }
    }
    assert_none(differences);
}

#[test]
fn every_corpus_query_gives_the_same_as_matches() {
    let catalogs = nql::stdlib::corpus::load_catalogs(CORPUS);
    let corpus: serde_json::Value = serde_json::from_str(CORPUS).unwrap();
    let mut queries: Vec<(&str, &str)> = Vec::new();
    for family in corpus["families"].as_array().unwrap() {
        let catalog = family["catalog"].as_str().unwrap();
        for query in family["queries"].as_array().unwrap() {
            queries.push((catalog, query.as_str().unwrap()));
        }
    }
    for (name, pairs) in corpus["equivalences"].as_object().unwrap() {
        let catalog = corpus["equivalence_catalogs"][name].as_str().unwrap();
        let pairs = pairs.as_array().unwrap().iter();
        for query in pairs.flat_map(|pair| pair.as_array().unwrap()) {
            queries.push((catalog, query.as_str().unwrap()));
        }
    }
    let (mut compared, mut fired) = (0, Vec::new());
    let mut differences = Vec::new();
    for (name, query) in queries {
        let catalog = &catalogs[name];
        let Ok(built) = build(catalog, query) else {
            continue;
        };
        let rewritten = matches(&built.plan, built.root);
        compared += 1;
        if match_count(&rewritten.plan, rewritten.root) > 0 {
            fired.push(format!("{name}: {query}"));
        }
        let difference = difference(catalog, &built, &rewritten);
        differences.extend(difference.map(|d| format!("{query} on {name}\n{d}")));
    }
    println!(
        "compared {compared}, matched {}:\n{}",
        fired.len(),
        fired.join("\n")
    );
    assert_none(differences);
}

/// Orders and customers related both ways, as in `session.rs`.
fn linked() -> SchemaCatalog {
    let log = Log::default();
    let customers = record("customer", vec![field("id", int()), field("name", text())]);
    let orders = record(
        "order",
        vec![
            field("id", int()),
            field("customer_id", optional(int())),
            field("total", int()),
        ],
    );
    let customer_rows = vec![
        row(vec![Int(1), t("Ann")]),
        row(vec![Int(2), t("Bo")]),
        row(vec![Int(3), t("Cy")]),
    ];
    let order_rows = vec![
        row(vec![Int(10), Int(1), Int(5)]),
        row(vec![Int(11), Int(2), Int(70)]),
        row(vec![Int(12), Int(1), Int(30)]),
        row(vec![Int(13), Int(9), Int(1)]),
        row(vec![Int(14), Null, Int(2)]),
    ];
    let source = |name: &str, record: &nql::package::Record, rows: Vec<Value>| {
        let ty = list(record.ty());
        let reader = Rows::new(name, &ty, rows, Mode::Honest, &log);
        Source::new(ty, reader)
    };
    let customer_source = source("customers", &customers, customer_rows);
    let order_source = source("orders", &orders, order_rows.clone());
    orders.relate(
        "customer",
        customers.ty(),
        &customer_source,
        &[("customer_id", "id")],
    );
    orders.relate(
        "maybe",
        optional(customers.ty()),
        &customer_source,
        &[("customer_id", "id")],
    );
    customers.relate(
        "orders",
        list(orders.ty()),
        &order_source,
        &[("id", "customer_id")],
    );
    let mut catalog = SchemaCatalog::new();
    catalog.register_source("customers", customer_source);
    catalog.register_source("orders", source("orders", &orders, order_rows));
    catalog
}

#[test]
fn links_as_matches_give_the_same() {
    let catalog = linked();
    // Each query, and how many matches and targets it has.
    let queries = [
        ("customers.{name, n: count(orders), spent: sum(orders.total)}", 1, 1),
        ("customers.{name, big: orders[total > 20].id}", 1, 1),
        ("orders[id < 13].{id, n: count(customer.orders)}", 2, 2),
        ("orders[id != 13].customer.name", 1, 1),
        ("orders.customer.name", 1, 1),
        ("orders.maybe.name", 1, 1),
        ("count(orders.customer)", 1, 1),
        ("orders.{a: customer.name, b: maybe.name}", 2, 1),
        ("orders[id = 10].customer", 1, 1),
        ("group(orders[id < 13], by: {customer}).{n: count(value), who: customer.name, first: value.customer.id}", 2, 1),
        ("[orders[id < 12], orders[id < 11]].customer.name", 1, 1),
        ("customers[id > 100].orders.total", 1, 1),
        ("customers[0].orders.total", 1, 1),
        ("customers[9].orders.total", 1, 1),
        ("customers[0].orders[0].customer.name", 2, 2),
        ("customers[9].orders[0].maybe.name", 2, 2),
        ("orders[9].customer.name", 1, 1),
        ("orders[3].customer", 1, 1),
        ("orders[3].maybe", 1, 1),
        ("customers.{id, o: orders.{id, c: customer.orders.total}}", 3, 2),
    ];
    let mut differences = Vec::new();
    for (query, matched, targets) in queries {
        let built = build(&catalog, query).unwrap_or_else(|e| panic!("{query}: {e}"));
        let rewritten = links_as_matches(&built.plan, built.root);
        let nodes = post_order(&rewritten.plan, rewritten.root);
        let targeted = nodes
            .iter()
            .filter(|&&id| matches!(rewritten.plan.kind(id), NodeKind::Target { .. }))
            .count();
        let found = (match_count(&rewritten.plan, rewritten.root), targeted);
        assert_eq!(found, (matched, targets), "{query}");
        let difference = difference(&catalog, &built, &rewritten);
        differences.extend(difference.map(|d| format!("{query}\n{d}")));
    }
    assert_none(differences);
}

/// `cargo test --release -p nql --test matches -- --ignored --nocapture`.
#[test]
#[ignore = "a timing"]
fn matching_is_faster_than_filtering_every_pair() {
    let customer = record("customer", vec![field("id", int()), field("name", text())]);
    let order = record(
        "order",
        vec![field("customer_id", int()), field("total", int())],
    );
    // As built, the second query holds several values for every pair of a
    // customer and an order: at 2,000 by 20,000 it needs more than 16 GB.
    let timed = [
        (
            2_000,
            20_000,
            "customers.{name, n: count(orders[customer_id = id])}",
            true,
        ),
        (
            1_000,
            10_000,
            "customers.{c: it, name, mine: orders[customer_id = c.id and total > 10]}",
            true,
        ),
        (
            2_000,
            20_000,
            "customers.{c: it, name, mine: orders[customer_id = c.id and total > 10]}",
            false,
        ),
    ];
    for (customers, orders, query, compared) in timed {
        let mut catalog = SchemaCatalog::new();
        let rows = (0..customers)
            .map(|i| row(vec![Int(i), t(&format!("c{i}"))]))
            .collect();
        register(&mut catalog, "customers", &customer, rows);
        let rows = (0..orders)
            .map(|i| row(vec![Int(i % customers), Int(i % 100)]))
            .collect();
        register(&mut catalog, "orders", &order, rows);
        let built = build(&catalog, query).unwrap();
        let rewritten = matches(&built.plan, built.root);
        let run = |plan: &Plan, root| {
            let start = Instant::now();
            let value = Executor::new(&catalog).execute(plan, root).unwrap();
            (start.elapsed(), value)
        };
        let (after, found) = run(&rewritten.plan, rewritten.root);
        let before = compared.then(|| {
            let (before, expected) = run(&built.plan, built.root);
            assert!(expected == found);
            before
        });
        println!("{customers} by {orders}, {query}: before {before:?}, after {after:?}");
    }
}

#[test]
fn a_session_runs_matches_and_streams_their_donor() {
    let customer = record("customer", vec![field("id", int()), field("name", text())]);
    let order = record(
        "order",
        vec![field("customer_id", int()), field("total", int())],
    );
    let customers = vec![row(vec![Int(1), t("a")]), row(vec![Int(2), t("b")])];
    let orders = vec![row(vec![Int(1), Int(5)]), row(vec![Int(1), Int(20)])];
    let session = || {
        let mut session = Session::new();
        let ty = list(customer.ty());
        session.bind("customers", Source::value(ty, many(customers.clone())));
        let ty = list(order.ty());
        session.bind("orders", Source::value(ty, many(orders.clone())));
        session
    };
    let query = "customers.{c: it, n: count(orders[customer_id = c.id and total > 10])}";
    let matched = session().prepare(query).unwrap();
    let filtered = session().without_matches().prepare(query).unwrap();
    assert!(matched.explain().contains("= match "));
    assert!(!filtered.explain().contains("= match "));
    assert!(matched.streams());
    assert!(matched.run().unwrap() == filtered.run().unwrap());

    // The step names the rows matched and where each equality is written.
    let written: Vec<(String, Vec<String>)> = matched
        .steps()
        .into_iter()
        .filter_map(|step| match step {
            Step::Match { of, on } => {
                let on = on.into_iter().map(|span| {
                    let span = span.expect("an equality the query wrote");
                    query[span.start..span.end].to_string()
                });
                Some((of, on.collect()))
            }
            _ => None,
        })
        .collect();
    let expected = ("orders".to_string(), vec!["customer_id = c.id".to_string()]);
    assert_eq!(written, [expected]);
}
