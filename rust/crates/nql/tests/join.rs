//! A join across two sources written as a filter: how long 10,000 rows each
//! take, by hash and by key.

mod support;

use std::time::Instant;

use nql::package::prelude::*;
use nql::session::Session;
use support::{Log, Mode, Rows};

fn session(mode: Option<Mode>, rows: i64) -> Session {
    let int = || primitive(&PrimitiveType::new("int"));
    let commit = record("commit", vec![field("sha", int())]);
    let deploy = record("deploy", vec![field("id", int()), field("commit", int())]);
    let commits: Vec<Value> = (0..rows)
        .map(|i| Value::Struct(vec![Value::Int(i)]))
        .collect();
    let deploys: Vec<Value> = (0..rows)
        .map(|i| Value::Struct(vec![Value::Int(i), Value::Int(i)]))
        .collect();
    let mut session = Session::new();
    let ty = list(commit.ty());
    session.bind("commits", Source::value(ty, Value::List(commits)));
    let ty = list(deploy.ty());
    let source = match mode {
        Some(mode) => {
            let reader = Rows::new("deploys", &ty, deploys, mode, &Log::default());
            Source::new(ty, reader)
        }
        None => Source::value(ty, Value::List(deploys)),
    };
    session.bind("deploys", source);
    session
}

const QUERY: &str = "commits.{sha, d: deploys[commit = sha].id}";

#[test]
fn a_join_by_hash_gives_what_the_filter_gives() {
    let hashed = session(None, 300).prepare(QUERY).unwrap();
    assert!(hashed.explain().contains("lookup "), "{}", hashed.explain());
    let tested = session(None, 300)
        .without_pushdown()
        .prepare(QUERY)
        .unwrap();
    assert_eq!(hashed.run().unwrap(), tested.run().unwrap());
}

#[test]
#[ignore = "a measurement; run in release with --nocapture"]
fn measure_a_join_of_ten_thousand() {
    for (name, mode) in [("in memory, hashed", None), ("by key", Some(Mode::Honest))] {
        let prepared = session(mode, 10_000).prepare(QUERY).unwrap();
        let start = Instant::now();
        prepared.run().unwrap();
        println!("{name}: {:?}", start.elapsed());
    }
    for rows in [1_000, 3_000, 10_000] {
        let prepared = session(None, rows)
            .without_pushdown()
            .prepare(QUERY)
            .unwrap();
        let start = Instant::now();
        prepared.run().unwrap();
        println!("rows x rows, {rows}: {:?}", start.elapsed());
    }
}
