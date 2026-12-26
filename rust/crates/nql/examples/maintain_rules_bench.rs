//! The rules that keep tables over 100,000 rows: each query's first step
//! against the executor, then the time a step of one changed row takes.
//!
//! `cargo run --release -p nql --example maintain_rules_bench`

use std::time::Instant;

use nql::change::{Change, Entry, Held, Key, ListChange};
use nql::exec::Executor;
use nql::maintain::{Moves, SourceChange, View, ViewOptions};
use nql::plan::builder::Builder;
use nql::plan::catalog::SchemaCatalog;
use nql::stdlib::corpus::load_catalog_text;
use nql::types::value::Value;

const ROWS: i64 = 100_000;
const CHANGES: i64 = 1_000;

/// Rows of an id, a total and a key `k` of `keys` values.
fn catalog(keys: i64) -> SchemaCatalog {
    let int = r#"{"kind":{"primitive":"int"},"optional":false}"#;
    let rows: Vec<String> = (0..ROWS)
        .map(|id| format!(r#"{{"id":{id},"total":{id},"k":{}}}"#, id % keys))
        .collect();
    let ty = format!(
        r#"{{"kind":{{"list":{{"alignment":"it","item":{{"kind":{{"struct":[
            {{"name":"id","type":{int}}},{{"name":"total","type":{int}}},
            {{"name":"k","type":{int}}}]}},"optional":false}}}}}},"optional":false}}"#
    );
    load_catalog_text(&format!(
        r#"[{{"name":"it","type":{ty},"value":[{}]}}]"#,
        rows.join(",")
    ))
}

/// A change of one row's total.
fn total(row: i64, total: i64) -> ListChange {
    let total = Change::Set(Held::Value(Value::Int(total)));
    let entry = Entry::Update {
        place: None,
        change: Change::fields(vec![(1, total)]),
    };
    let change = ListChange::build(vec![(Key::index(row as usize), entry)]);
    let Some(Change::List(change)) = change else {
        panic!("a change");
    };
    change
}

fn run(query: &str, keys: i64, change: impl Fn(i64) -> ListChange) {
    let mut catalog = catalog(keys);
    catalog.set_input("it");
    let ast = nql::syntax::parser::parse(query).expect("parses");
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
    let source = view.sources().next().expect("a source").id;
    let start = Instant::now();
    view.step(Vec::new()).expect("the first step");
    let first = start.elapsed();

    let step = |view: &mut View, step: i64| {
        let change = SourceChange::Change(Change::List(change(step)));
        view.step(vec![(source, change)]).expect("a step")
    };
    // The first change also gives the source's rows their tree.
    let start = Instant::now();
    step(&mut view, 0);
    let second = start.elapsed();
    let start = Instant::now();
    let mut size = 0;
    for at in 1..=CHANGES {
        let given = step(&mut view, at);
        size += given.change.map_or(0, |change| change.size());
    }
    let each = start.elapsed() / CHANGES as u32;

    println!("{query}, {keys} keys");
    println!("  batch {batch:?}, first step {first:?}, first change {second:?}");
    println!("  each change {each:?} ({size} leaves given in {CHANGES} steps)");
}

/// One row's total changes to another.
fn some_row(step: i64) -> ListChange {
    total(step * 7919 % ROWS, step * 101 % ROWS)
}

fn main() {
    for query in [
        "it[total > 10].{id, double: total * 2}",
        "group(it, by: {k}).{k, n: count(value), t: sum(value.total)}",
    ] {
        appends(query);
    }
    let group = "group(it, by: {k}).{k, n: count(value), t: sum(value.total)}";
    run(group, 100, some_row);
    run(group, 50_000, some_row);
    run("sort(it, by: {t: desc(total)})[:10]", 100, some_row);
    // A row of the window leaves it, each time.
    run("sort(it, by: {t: desc(total)})[:10]", 100, |step| {
        total(ROWS - 1 - step, -step)
    });
    // The greatest goes, each time.
    run("max(it.total)", 100, |step| {
        let entry = (Key::index((ROWS - 1 - step) as usize), Entry::Remove);
        match ListChange::build(vec![entry]) {
            Some(Change::List(change)) => change,
            _ => panic!("a change"),
        }
    });
    run("distinct(it.k)", 100, |step| {
        let row = step * 7919 % ROWS;
        let k = Change::Set(Held::Value(Value::Int(step % 150)));
        let entry = Entry::Update {
            place: None,
            change: Change::fields(vec![(2, k)]),
        };
        match ListChange::build(vec![(Key::index(row as usize), entry)]) {
            Some(Change::List(change)) => change,
            _ => panic!("a change"),
        }
    });
}

/// Rows appended one at a time, taken as columns and walked.
fn appends(query: &str) {
    let mut catalog = catalog(100);
    catalog.set_input("it");
    let ast = nql::syntax::parser::parse(query).expect("parses");
    let functions = nql::stdlib::function_catalog();
    let types = nql::stdlib::types::type_catalog();
    let built = Builder::new(&catalog, &functions, &types)
        .build(&ast)
        .expect("builds");
    for columns in [true, false] {
        let options = ViewOptions {
            whole: false,
            moves: Some(Moves::Grows),
            every_node: false,
        };
        let mut view = View::new(&built.plan, built.root, &catalog, options).expect("a view");
        if !columns {
            view.without_bulk();
        }
        let source = view.sources().next().expect("a source").id;
        view.step(Vec::new()).expect("the first step");
        let start = Instant::now();
        for row in ROWS..ROWS + CHANGES {
            let value = [row, row % 977, row % 100].map(|n| Held::Value(Value::Int(n)));
            let entry = Entry::Insert {
                place: None,
                value: Held::Struct(value.to_vec().into()),
            };
            let change = ListChange::build(vec![(Key::index(row as usize), entry)]);
            let change = SourceChange::Change(change.expect("a row"));
            view.step(vec![(source, change)]).expect("a step");
        }
        let each = start.elapsed() / CHANGES as u32;
        let way = if columns { "as columns" } else { "walked" };
        println!("{query}: each row appended {each:?} {way}");
    }
}
