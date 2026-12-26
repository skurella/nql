//! What a review found, each as a query or a read that went wrong.

mod support;

use nql::package::prelude::*;
use nql::session::Session;
use support::{table, TestDatabase};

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

/// What a column's guard keeps in SQL is what its decoder reads as an error.
#[test]
fn guards_are_of_the_error_values() {
    use nql::package::testing::{read, read_with};
    let nines = "9".repeat(38);
    let numerics = [
        "NULL".to_string(),
        "0".to_string(),
        "'NaN'".to_string(),
        "'Infinity'".to_string(),
        "'-Infinity'".to_string(),
        nines.clone(),
        format!("-{nines}"),
        "1e38".to_string(),
        "1e-38".to_string(),
        "1e-39".to_string(),
        format!("0.{}", "0".repeat(38)),
        format!("1.{}", "0".repeat(37)),
        format!("1.{}", "0".repeat(38)),
        format!("10.{}", "0".repeat(37)),
    ];
    let numerics: Vec<&str> = numerics.iter().map(String::as_str).collect();
    let cases: [(&str, &[&str]); 5] = [
        ("numeric", &numerics),
        ("numeric(10,2)", &["NULL", "1", "'NaN'"]),
        (
            "date",
            &[
                "NULL",
                "'2024-01-01'",
                "'infinity'",
                "'-infinity'",
                "'5874897-12-31'",
            ],
        ),
        (
            "timestamp",
            &["NULL", "'2024-01-01'", "'infinity'", "'-infinity'"],
        ),
        (
            "timestamptz",
            &["NULL", "'2024-01-01'", "'infinity'", "'-infinity'"],
        ),
    ];
    let mut sql = String::new();
    let mut tables = Vec::new();
    for (ty, values) in cases {
        for value in values {
            let name = format!("t{}", tables.len());
            sql.push_str(&format!(
                "CREATE TABLE {name} (id int PRIMARY KEY, c {ty});
                 INSERT INTO {name} VALUES (1, {value});\n"
            ));
            tables.push((name, ty, value.to_string()));
        }
    }
    let Some(db) = TestDatabase::new("guards", &sql) else {
        return;
    };
    let database = db.open();
    let mut wrong = Vec::new();
    for (name, ty, value) in tables {
        let t = table(&database, &name);
        let Value::Struct(row) = read(&t).unwrap().remove(0) else {
            panic!("a row")
        };
        let is_error = matches!(row[1], Value::Error(_));
        let record = nql::types::ty::struct_element(&t.ty);
        let column = record.fields[1].ty.kind.as_primitive().unwrap().clone();
        let has = RowExpr::Call(
            "has_value".into(),
            vec![RowExpr::Field("c".to_string(), column)],
            PrimitiveType::bool(),
        );
        let request = Request {
            filter: vec![RowExpr::Call(
                "not".into(),
                vec![has],
                PrimitiveType::bool(),
            )],
            ..Request::default()
        };
        assert_eq!(t.reader.accept(&request), Accept::AtLeast);
        let kept = !read_with(&t, &request).unwrap().is_empty();
        if kept != (is_error || row[1] == Value::Null) {
            wrong.push(format!("{ty} {value}: error {is_error}, kept {kept}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
