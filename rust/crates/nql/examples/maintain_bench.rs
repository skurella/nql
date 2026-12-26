//! A view over 100,000 rows: its first step against the executor, then the
//! time a step of one changed row takes.
//!
//! `cargo run --release -p nql --example maintain_bench`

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
const QUERY: &str = "it[total > 10].{id, double: total * 2}";

fn catalog() -> SchemaCatalog {
    let int = r#"{"kind":{"primitive":"int"},"optional":false}"#;
    let rows: Vec<String> = (0..ROWS)
        .map(|id| format!(r#"{{"id":{id},"total":{}}}"#, id % 100))
        .collect();
    let ty = format!(
        r#"{{"kind":{{"list":{{"alignment":"it","item":{{"kind":{{"struct":[
            {{"name":"id","type":{int}}},{{"name":"total","type":{int}}}]}},
            "optional":false}}}}}},"optional":false}}"#
    );
    load_catalog_text(&format!(
        r#"[{{"name":"it","type":{ty},"value":[{}]}}]"#,
        rows.join(",")
    ))
}

fn main() {
    let mut catalog = catalog();
    catalog.set_input("it");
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
    let source = view.sources().next().expect("a source").id;
    let start = Instant::now();
    view.step(Vec::new()).expect("the first step");
    let first = start.elapsed();

    // One row changes: its total, so that it stays, comes or goes.
    let change = |step: i64| {
        let row = step * 7919 % ROWS;
        let total = Change::Set(Held::Value(Value::Int(step % 50)));
        let entry = Entry::Update {
            place: None,
            change: Change::fields(vec![(1, total)]),
        };
        let change = ListChange::build(vec![(Key::index(row as usize), entry)]);
        vec![(source, SourceChange::Change(change.expect("a change")))]
    };

    // The first change also gives the source's rows their tree.
    let start = Instant::now();
    view.step(change(0)).expect("a step");
    let second = start.elapsed();
    let start = Instant::now();
    let mut size = 0;
    for step in 1..=CHANGES {
        let given = view.step(change(step)).expect("a step");
        size += given.change.map_or(0, |change| change.size());
    }
    let each = start.elapsed() / CHANGES as u32;

    println!("{QUERY} over {ROWS} rows");
    println!("batch executor   {batch:?}");
    println!("first step       {first:?}");
    println!("first change     {second:?}");
    println!("each change      {each:?} ({size} leaves given in {CHANGES} steps)");
}
