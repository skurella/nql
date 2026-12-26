//! What a review found, each as a query or a read that went wrong.

use std::path::{Path, PathBuf};

use nql::package::prelude::*;
use nql::session::Session;

fn file(name: &str, sql: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("nql-{}-review-{name}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let connection = rusqlite::Connection::open(&path).unwrap();
    connection.execute_batch(sql).unwrap();
    path
}

fn session(path: &Path, pushes_down: bool) -> Session {
    let mut session = Session::new().with(nql_sqlite::package());
    if !pushes_down {
        session = session.without_pushdown();
    }
    let location = path.to_str().unwrap();
    session
        .open_location(None, location, Options::new())
        .unwrap();
    session
}

/// The result of `query` as JSON, or its error.
fn json(session: &Session, query: &str) -> String {
    let run = || {
        let prepared = session.prepare(query)?;
        let value = prepared.run()?;
        Ok::<_, nql::session::Error>(
            nql_sql::json_text(&value, prepared.ty()).unwrap_or_else(|e| format!("error: {e}")),
        )
    };
    run().unwrap_or_else(|e| format!("error: {}", e.message))
}

/// The result of each query, which pushing down must not change.
fn both(path: &Path, queries: &[(&str, &str)]) {
    let (pushed, whole) = (session(path, true), session(path, false));
    let mut wrong = Vec::new();
    for (query, expected) in queries {
        for (session, how) in [(&pushed, "pushed"), (&whole, "in memory")] {
            let found = json(session, query);
            if found != *expected {
                wrong.push(format!("{query} ({how})\n  {found}\n  not {expected}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// D29: without a requested order, rows are in primary key order (rowid where
/// there is no key), whatever index SQLite would pick.
#[test]
fn rows_are_in_primary_key_order() {
    let path = file(
        "order",
        "CREATE TABLE p (id INTEGER PRIMARY KEY);
         INSERT INTO p VALUES (1);
         CREATE TABLE t (id INTEGER PRIMARY KEY, p INTEGER REFERENCES p, name TEXT, g INTEGER);
         CREATE INDEX t_name ON t (name);
         CREATE INDEX t_p ON t (p, name);
         INSERT INTO t VALUES (1, 1, 'c', 1), (2, 1, 'b', 2), (3, 1, 'a', 1);
         CREATE TABLE k (code TEXT PRIMARY KEY, name TEXT);
         CREATE INDEX k_name ON k (name, code);
         INSERT INTO k VALUES ('b', 'x'), ('a', 'y');
         CREATE TABLE n (name TEXT, other INTEGER);
         CREATE INDEX n_name ON n (name);
         INSERT INTO n VALUES ('b', 1), ('a', 2);",
    );
    both(
        &path,
        &[
            ("t.name", r#"["c","b","a"]"#),
            ("t[0].name", r#""c""#),
            ("t[0].id", "1"),
            ("t[:2].name", r#"["c","b"]"#),
            ("p[0].t.name", r#"["c","b","a"]"#),
            ("p.(t[0].name)", r#"["c"]"#),
            ("k.name", r#"["y","x"]"#),
            ("n.name", r#"["b","a"]"#),
            // The sort is stable.
            ("sort(t, by: {g}).name", r#"["c","a","b"]"#),
            ("sort(t, by: {g})[0].name", r#""c""#),
        ],
    );
}
