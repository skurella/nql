//! What a review found, each as a query or a read that went wrong.

mod support;

use nql::package::prelude::*;
use nql::session::Session;
use support::TestDatabase;

fn session(db: &TestDatabase, pushes_down: bool) -> Session {
    let mut session = Session::new().with(nql_postgres::package());
    if !pushes_down {
        session = session.without_pushdown();
    }
    session
        .open_location(None, &db.url, Options::new())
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
fn both(db: &TestDatabase, queries: &[(&str, &str)]) {
    let (pushed, whole) = (session(db, true), session(db, false));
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

/// D29: without a requested order, rows are in primary key order, wherever
/// they lie in the table.
#[test]
fn rows_are_in_primary_key_order() {
    let sql = "CREATE TABLE p (id int PRIMARY KEY);
        INSERT INTO p VALUES (1);
        CREATE TABLE t (id int PRIMARY KEY, p int REFERENCES p, name text, g int);
        INSERT INTO t VALUES (1, 1, 'c', 1), (2, 1, 'b', 2), (3, 1, 'a', 1);
        UPDATE t SET g = g WHERE id = 1;
        CREATE TABLE n (name text);
        INSERT INTO n VALUES ('b'), ('a');";
    let Some(db) = TestDatabase::new("roworder", sql) else {
        return;
    };
    both(
        &db,
        &[
            ("t.name", r#"["c","b","a"]"#),
            ("t[0].name", r#""c""#),
            ("t[:2].id", "[1,2]"),
            ("p[0].t.id", "[1,2,3]"),
            ("p.(t[0].id)", "[1]"),
            ("n.name", r#"["b","a"]"#),
            ("sort(t, by: {g}).name", r#"["c","a","b"]"#),
            ("sort(t, by: {g})[0].name", r#""c""#),
        ],
    );
}
