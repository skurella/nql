//! A view over 10,000 customers with their 100,000 orders counted: its first
//! step against the executor, then the time a step of one changed row takes.
//!
//! `cargo run --release -p nql --example maintain_links_bench`

use std::time::{Duration, Instant};

use nql::exec::Executor;
use nql::maintain::{Moves, SourceChange, SourceId, View, ViewOptions};
use nql::package::prelude::*;
use nql::package::testing::Tables;
use nql::package::{RowChange, TableChange};
use nql::plan::builder::Builder;
use nql::plan::catalog::SchemaCatalog;
use nql::types::element::PrimitiveType;

const CUSTOMERS: i64 = 10_000;
const ORDERS: i64 = 100_000;
const CHANGES: i64 = 1_000;
const QUERY: &str = "customers.{name, n: count(orders)}";

fn customer(id: i64, name: &str) -> Value {
    Value::Struct(vec![Value::Int(id), Value::Text(name.into())])
}

fn order(id: i64, customer: i64) -> Value {
    Value::Struct(vec![Value::Int(id), Value::Int(customer)])
}

fn catalog() -> SchemaCatalog {
    let int = || primitive(&PrimitiveType::new("int"));
    let text = primitive(&PrimitiveType::new("text"));
    let customers = record("customer", vec![field("id", int()), field("name", text)]);
    let orders = record(
        "order",
        vec![field("id", int()), field("customer_id", int())],
    );
    let tables = Tables::new();
    let rows = (0..ORDERS).map(|id| order(id, id % CUSTOMERS)).collect();
    let order_source = tables.table("orders", orders.ty(), &["id"], rows);
    let rows = (0..CUSTOMERS)
        .map(|id| customer(id, &format!("customer {id}")))
        .collect();
    let customer_source = tables.table("customers", customers.ty(), &["id"], rows);
    customers.relate(
        "orders",
        order_source.ty.clone(),
        &order_source,
        &[("id", "customer_id")],
    );
    let mut catalog = SchemaCatalog::new();
    catalog.register_source("customers", customer_source);
    catalog
}

fn main() {
    let catalog = catalog();
    let ast = nql::syntax::parser::parse(QUERY).expect("parses");
    let functions = nql::stdlib::function_catalog();
    let types = nql::stdlib::types::type_catalog();
    let built = Builder::new(&catalog, &functions, &types)
        .build(&ast)
        .expect("builds");

    let start = Instant::now();
    let result = Executor::new(&catalog).execute(&built.plan, built.root);
    let batch = start.elapsed();
    result.expect("runs");

    let mut view = View::new(
        &built.plan,
        built.root,
        &catalog,
        ViewOptions {
            whole: false,
            moves: Some(Moves::Anything),
            every_node: false,
        },
    )
    .expect("a view");
    let source = |view: &View, table: &str| {
        let mut sources = view.sources();
        let found = sources.find(|s| s.feed.expect("a feed").table == table);
        found.expect("a source").id
    };
    let (customers, orders) = (source(&view, "customers"), source(&view, "orders"));
    let start = Instant::now();
    view.step(Vec::new()).expect("the first step");
    let first = start.elapsed();

    println!("{QUERY}: {CUSTOMERS} customers, {ORDERS} orders");
    println!("batch executor     {batch:?}");
    println!("first step         {first:?}");

    let mut time = |name: &str, source: SourceId, change: &dyn Fn(i64) -> RowChange| {
        let step = |view: &mut View, at: i64| {
            let change = TableChange::Rows(vec![change(at)]);
            let given = view.step(vec![(source, SourceChange::Table(change))]);
            given
                .expect("a step")
                .change
                .map_or(0, |change| change.size())
        };
        // The first change of a source gives its rows their tree.
        let start = Instant::now();
        step(&mut view, 0);
        let tree = start.elapsed();
        let start = Instant::now();
        let size: usize = (1..=CHANGES).map(|at| step(&mut view, at)).sum();
        let each: Duration = start.elapsed() / CHANGES as u32;
        println!("{name:<18} {each:?} each ({size} leaves given; the first {tree:?})");
    };
    time("an order inserted", orders, &|at| {
        RowChange::Insert(order(ORDERS + at, at * 7 % CUSTOMERS))
    });
    time("an order moved", orders, &|at| RowChange::Update {
        before: None,
        after: order(at * 89, (at * 89 + 1) % CUSTOMERS),
        unchanged: Vec::new(),
    });
    time("a customer renamed", customers, &|at| RowChange::Update {
        before: None,
        after: customer(at, "renamed"),
        unchanged: Vec::new(),
    });
    time("a customer removed", customers, &|at| {
        RowChange::Delete(customer(CUSTOMERS - 1 - at, ""))
    });
}
