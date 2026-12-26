//! `cargo run --release --example bench -- events.parquet`: each query with nql
//! in memory over the `parquet` reader, through the `datafusion` package, and
//! in DataFusion alone.

use std::time::{Duration, Instant};

use datafusion::prelude::{ParquetReadOptions, SessionContext};
use nql::package::prelude::*;
use nql::package::Run;
use nql::session::Session;

/// The median of five runs after one to warm up; of three where a run takes
/// over a second.
fn timed<T>(mut run: impl FnMut() -> T) -> (Duration, T) {
    let start = Instant::now();
    let mut last = run();
    let count = if start.elapsed() > Duration::from_secs(1) {
        3
    } else {
        5
    };
    let mut times: Vec<Duration> = (0..count)
        .map(|_| {
            let start = Instant::now();
            last = run();
            start.elapsed()
        })
        .collect();
    times.sort();
    (times[count / 2], last)
}

fn session(package: &str, path: &str) -> Session {
    let mut session = Session::new().with(nql_datafusion::package());
    if package == "datafusion" {
        session
            .open("events", package, Options::at(path))
            .expect("opens");
    } else {
        let mut files = nql_arrow::parquet()
            .open(Options::at(path), &Context::none())
            .expect("opens");
        files.ty = nql_datafusion::with_standard_types("events", &files).expect("a table");
        session.bind("events", files);
    }
    session
}

fn size(value: &Value) -> String {
    match value {
        Value::List(rows) => format!("{} rows", rows.len()),
        other => format!("{other:?}"),
    }
}

fn main() {
    let path = std::env::args().nth(1).expect("a parquet file");
    let queries = [
        ("sum", "sum(events.amount)", "select sum(amount) from t"),
        (
            "count, filtered",
            "count(events[amount > 500])",
            "select count(*) from t where amount > 500",
        ),
        (
            "filtered projection",
            "events[amount > 990].{id, name}",
            "select id, name from t where amount > 990",
        ),
        (
            "top 10",
            "sort(events, by: {k: desc(score)})[:10].{id, score}",
            "select id, score from t order by score desc limit 10",
        ),
        (
            "group",
            "group(events, by: {region}, into: {n: count(it), total: sum(amount)})",
            "select region, count(*), sum(amount) from t group by region",
        ),
    ];
    let memory = session("parquet", &path);
    let through = session("datafusion", &path);
    let runtime = tokio::runtime::Runtime::new().expect("a runtime");
    let context = SessionContext::new();
    runtime
        .block_on(context.register_parquet("t", &path, ParquetReadOptions::default()))
        .expect("registers");
    for (name, nql, sql) in queries {
        println!("## {name}: {nql}");
        let mut results = Vec::new();
        for (how, session) in [("nql, parquet", &memory), ("nql, datafusion", &through)] {
            match session.prepare(nql) {
                Ok(prepared) => {
                    let (time, value) = timed(|| prepared.run().expect("runs"));
                    println!("{how:16} {time:>10.1?}  {}", size(&value));
                    results.push(value);
                    if how == "nql, datafusion" {
                        println!("{}", prepared.explain());
                    }
                }
                Err(error) => println!("{how:16} {}", error.report()),
            }
        }
        if let [a, b] = &results[..] {
            println!("same result: {}", a == b);
        }
        let (time, rows) = timed(|| {
            let batches = runtime.block_on(async { context.sql(sql).await?.collect().await });
            let batches = batches.expect("runs");
            batches.iter().map(|b| b.num_rows()).sum::<usize>()
        });
        println!("{:16} {time:>10.1?}  {rows} rows", "datafusion alone");
    }

    // The planner does not push order and limit yet: the Request itself.
    let source = nql_datafusion::package()
        .open(Options::at(&path), &Context::none())
        .expect("opens");
    let Kind::List(list) = &source.ty.kind else {
        panic!("a list");
    };
    let record = list.item.kind.as_struct().expect("a struct");
    let score = record
        .get_field("score")
        .ty
        .kind
        .as_primitive()
        .expect("primitive");
    let request = Request {
        order: vec![(
            RowExpr::Field("score".into(), score.clone()),
            Direction::Descending,
        )],
        limit: Some(Limit {
            skip: 0,
            take: Some(10),
        }),
        fields: Some(vec!["id".into(), "score".into()]),
        ..Request::default()
    };
    assert_eq!(source.reader.accept(&request), Accept::Exactly);
    let (time, rows) = timed(|| {
        let batches = source.reader.read(&[Vec::new()], &request, &Run::new());
        batches.expect("reads").collect_rows().expect("rows")
    });
    println!("## top 10 as a Request: {time:.1?}");
    for row in rows.iter().take(3) {
        println!("  {row:?}");
    }
    if let Ok(prepared) = memory.prepare("sort(events, by: {k: desc(score)})[:10]") {
        let Value::List(expected) = prepared.run().expect("runs") else {
            panic!("a list");
        };
        let pick = |v: &Value| match v {
            Value::Struct(f) => f[0].clone(),
            other => other.clone(),
        };
        let same = expected.iter().map(pick).eq(rows.iter().map(pick));
        println!("same ids as in memory: {same}");
    }
}
