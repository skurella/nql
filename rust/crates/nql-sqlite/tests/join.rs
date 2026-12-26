//! A join of two tables written as a filter, pushed down as a keyed read.

use std::time::Instant;

use nql::package::prelude::*;
use nql::session::Session;

#[test]
fn a_join_reads_by_key() {
    let rows: i64 = std::env::var("NQL_JOIN_ROWS").map_or(100, |n| n.parse().unwrap());
    let path = std::env::temp_dir().join(format!("nql-join-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let sql = format!(
        "CREATE TABLE commits (sha INTEGER PRIMARY KEY);
         CREATE TABLE deploys (id INTEGER PRIMARY KEY, sha INTEGER NOT NULL);
         CREATE INDEX by_sha ON deploys (sha);
         WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {rows})
         INSERT INTO commits SELECT i FROM n;
         INSERT INTO deploys SELECT sha, sha FROM commits;"
    );
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(&sql)
        .unwrap();
    let mut session = Session::new().with(nql_sqlite::package());
    session
        .open_location(Some("db"), path.to_str().unwrap(), Options::new())
        .unwrap();
    let query = "db.commits.{c => sha: c.sha, ids: db.deploys[sha = c.sha].id}";
    let prepared = session.prepare(query).unwrap();
    let plan = prepared.explain();
    assert!(plan.contains("lookup "), "{plan}");
    let start = Instant::now();
    let Value::List(found) = prepared.run().unwrap() else {
        panic!("a list");
    };
    println!("{rows} x {rows} by key: {:?}", start.elapsed());
    assert_eq!(found.len(), rows as usize);
    assert!(found
        .iter()
        .all(|row| matches!(row, Value::Struct(v) if v[1] == Value::List(vec![v[0].clone()]))));
    std::fs::remove_file(path).unwrap();
}

#[test]
fn a_link_compares_keys_of_other_types_as_the_filter_does() {
    let path = std::env::temp_dir().join(format!("nql-keys-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(
            "CREATE TABLE a (f REAL, n NUMERIC);
             CREATE TABLE b (id INTEGER PRIMARY KEY, day DATE);
             INSERT INTO a VALUES (1.0, 1), (2.5, 2.5), (2.0, 2);
             INSERT INTO b VALUES (1, '1970-01-01'), (2, '1970-01-02');",
        )
        .unwrap();
    let mut session = Session::new().with(nql_sqlite::package());
    session
        .open_location(Some("db"), path.to_str().unwrap(), Options::new())
        .unwrap();
    for (name, key) in [("by_float", "f"), ("by_numeric", "n")] {
        session
            .relate("db.a", name, "db.b", &[(key, "id")])
            .unwrap();
        let link = format!("db.a.({name}.id)");
        let filter = format!("db.a.(x => db.b[id = x.{key}].id)");
        let run = |query: &str| session.prepare(query).unwrap().run().unwrap();
        assert_eq!(run(&link), run(&filter), "{name}");
        assert!(format!("{:?}", run(&link)).contains("Int(1)"), "{name}");
    }
    std::fs::remove_file(path).unwrap();
}
