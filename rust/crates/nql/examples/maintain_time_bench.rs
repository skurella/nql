//! The last hour of 100,000 rows, one a second apart, as the clock moves on:
//! the time a tick of one second takes.
//!
//! `cargo run --release -p nql --example maintain_time_bench`

use std::time::Instant;

use nql::change::Held;
use nql::maintain::{Moves, SourceChange, View, ViewOptions};
use nql::package::prelude::*;
use nql::plan::builder::Builder;
use nql::plan::catalog::SchemaCatalog;
use nql::types::element::PrimitiveType;
use nql::types::time::Timestamp;

const ROWS: i64 = 100_000;
const TICKS: i64 = 1_000;

fn time(secs: i64) -> Value {
    Value::Timestamp(Timestamp {
        secs: 1_700_000_000 + secs,
        nanos: 0,
    })
}

fn main() {
    let ts = || primitive(&PrimitiveType::new("timestamp"));
    let int = primitive(&PrimitiveType::new("int"));
    let order = NqlType::structure(vec![field("id", int), field("ts", ts())], false);
    let orders = (0..ROWS)
        .map(|id| Value::Struct(vec![Value::Int(id), time(id)]))
        .collect();
    let mut catalog = SchemaCatalog::new();
    catalog.register("orders", list(order), Value::List(orders));
    catalog.register("now", ts(), time(ROWS));

    for query in [
        "count(orders[ts > add_seconds(now, -3600)])",
        "orders[ts > add_seconds(now, -3600)].id",
    ] {
        let ast = nql::syntax::parser::parse(query).expect("parses");
        let functions = nql::stdlib::function_catalog();
        let types = nql::stdlib::types::type_catalog();
        let built = Builder::new(&catalog, &functions, &types)
            .build(&ast)
            .expect("builds");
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
        let now = view.sources().find(|s| s.name == "now").expect("now").id;
        let start = Instant::now();
        view.step(Vec::new()).expect("the first step");
        let first = start.elapsed();
        let start = Instant::now();
        let mut size = 0;
        for tick in 1..=TICKS {
            let change = SourceChange::Value(Held::Value(time(ROWS + tick)));
            let given = view.step(vec![(now, change)]).expect("a step");
            size += given.change.map_or(0, |change| change.size());
        }
        let each = start.elapsed() / TICKS as u32;
        println!("{query}: first step {first:?}, each tick {each:?} ({size} leaves in all)");
    }
}
