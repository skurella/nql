//! A larger subplan than one read, built by hand in DataFusion, against nql in
//! memory: `cargo run --release --example subplan -- events.parquet`.

use std::sync::Arc;
use std::time::Instant;

use datafusion::arrow::datatypes::DataType;
use datafusion::functions_aggregate::expr_fn::{array_agg, count, min, sum};
use datafusion::logical_expr::{cast, lit, ExprFunctionExt};
use datafusion::parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;
use datafusion::prelude::{ident, named_struct, DataFrame, SessionContext};
use nql::package::prelude::*;
use nql::session::Session;
use nql_datafusion::position::{Positioned, FILE, ROW};

async fn rows(frame: DataFrame) -> Vec<Value> {
    let batches = frame.collect().await.expect("runs");
    batches.iter().flat_map(nql_arrow::batch_to_rows).collect()
}

fn memory(path: &str, query: &str) -> Value {
    let mut session = Session::new();
    let mut files = nql_arrow::parquet()
        .open(Options::at(path), &Context::none())
        .expect("opens");
    files.ty = nql_datafusion::with_standard_types("events", &files).expect("a table");
    session.bind("events", files);
    let prepared = session.prepare(query).expect("prepares");
    let start = Instant::now();
    let value = prepared.run().expect("runs");
    println!("nql in memory: {:.2?}  {query}", start.elapsed());
    value
}

#[tokio::main]
async fn main() {
    let path = std::env::args().nth(1).expect("a parquet file");
    let file = std::fs::canonicalize(&path).expect("a file");
    let opened = std::fs::File::open(&file).expect("opens");
    let schema = ParquetRecordBatchReaderBuilder::try_new(opened)
        .expect("parquet")
        .schema()
        .clone();
    let context = SessionContext::new();
    let table = || {
        let provider = Positioned::new(vec![file.clone()], schema.clone());
        context.read_table(Arc::new(provider)).expect("a table")
    };
    // NQL's groups are in the order they first occur: the least place of each.
    let place = || ident(ROW);

    // group(…, into:): LQP GroupBy, then Aggregates over its `value`.
    let query = "group(events, by: {region}, into: {n: count(it), total: sum(amount)})";
    let expected = memory(&path, query);
    let start = Instant::now();
    let frame = table()
        .aggregate(
            vec![ident("region")],
            vec![
                count(lit(1_i64)).alias("n"),
                sum(cast(ident("amount"), DataType::Decimal128(38, 0))).alias("total"),
                min(place()).alias("first"),
            ],
        )
        .and_then(|f| f.sort(vec![ident("first").sort(true, false)]))
        .and_then(|f| {
            f.select(vec![
                ident("region"),
                ident("n"),
                cast(ident("total"), DataType::Int64).alias("total"),
            ])
        })
        .expect("a plan");
    let got = Value::List(rows(frame).await);
    println!(
        "datafusion:    {:.2?}  same: {}",
        start.elapsed(),
        got == expected
    );

    // group(…) alone: rows of {key, value: list(struct)}, by `array_agg`.
    let query = "group(events, by: {region})";
    let expected = memory(&path, query);
    let columns = ["id", "amount", "quantity", "score", "name"];
    let element = named_struct(columns.iter().flat_map(|c| [lit(*c), ident(*c)]).collect());
    for (how, ordered) in [("ordered array_agg", true), ("single partition", false)] {
        let start = Instant::now();
        let value = if ordered {
            array_agg(element.clone())
                .order_by(vec![
                    ident(FILE).sort(true, false),
                    place().sort(true, false),
                ])
                .build()
                .expect("an aggregate")
        } else {
            array_agg(element.clone())
        };
        let context = if ordered {
            context.clone()
        } else {
            SessionContext::new_with_config(
                datafusion::prelude::SessionConfig::new().with_target_partitions(1),
            )
        };
        let provider = Positioned::new(vec![file.clone()], schema.clone());
        let frame = context
            .read_table(Arc::new(provider))
            .and_then(|f| {
                f.aggregate(
                    vec![ident("region")],
                    vec![value.alias("value"), min(place()).alias("first")],
                )
            })
            .and_then(|f| f.sort(vec![ident("first").sort(true, false)]))
            .and_then(|f| f.select(vec![ident("region"), ident("value")]))
            .expect("a plan");
        let collected = frame.collect().await.expect("runs");
        let ran = start.elapsed();
        let got: Vec<Value> = collected
            .iter()
            .flat_map(nql_arrow::batch_to_rows)
            .collect();
        let total = start.elapsed();
        let same = Value::List(got.clone()) == expected;
        println!("datafusion, {how}: {ran:.2?} to Arrow, {total:.2?} to values  same: {same}");
        if !same {
            let shown = |v: &Value| format!("{v:?}").chars().take(300).collect::<String>();
            if let Value::List(expected) = &expected {
                println!(
                    "  memory     {}\n  datafusion {}",
                    shown(&expected[0]),
                    shown(&got[0])
                );
            }
        }
    }
}
