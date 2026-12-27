//! What a review found, each as a query or a read that went wrong.

use std::path::{Path, PathBuf};

use nql::package::prelude::*;
use nql::package::Aggregation;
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

/// Valid numbers far from 1 are not errors in a pushed aggregate.
#[test]
fn large_and_tiny_numerics() {
    let path = file(
        "numeric",
        "CREATE TABLE t (id INTEGER PRIMARY KEY, n NUMERIC NOT NULL);
         INSERT INTO t VALUES (1, 1e20), (2, 1e-30), (3, 5), (4, 9007199254740993);",
    );
    both(
        &path,
        &[
            ("max(t.n)", "100000000000000000000"),
            ("min(t.n)", "0.000000000000000000000000000001"),
        ],
    );
}

/// Datetimes in any of their forms, compared as times.
#[test]
fn least_datetimes() {
    let path = file(
        "datetimes",
        "CREATE TABLE t (id INTEGER PRIMARY KEY, at DATETIME NOT NULL);
         INSERT INTO t VALUES (1, '2024-01-05 10:00:00'), (2, '2024-01-05T09:00:00'),
           (3, '2024-01-05 12:00:00+05:00'), (4, '2024-01-05'), (5, '2024-01-04T23:00:00.5Z');",
    );
    both(
        &path,
        &[
            ("min(t.at)", r#""2024-01-04T23:00:00.5""#),
            ("max(t.at)", r#""2024-01-05T10:00:00""#),
            (r#"t[at < "2024-01-05 08:00:00"].id"#, "[3,4,5]"),
        ],
    );
}

/// A text that is not UTF-8 is an error value, which a pushed filter or
/// aggregate must not pass over, in a STRICT table too.
#[test]
fn texts_that_are_not_utf8() {
    let path = file(
        "utf8",
        "CREATE TABLE t (id INTEGER PRIMARY KEY, s TEXT NOT NULL) STRICT;
         INSERT INTO t VALUES (1, 'a'), (2, CAST(x'ff' AS TEXT));
         CREATE TABLE u (id INTEGER PRIMARY KEY, s TEXT NOT NULL, x);
         INSERT INTO u VALUES (1, 'a', 1), (2, CAST(x'ff' AS TEXT), CAST(x'ff' AS TEXT));",
    );
    let error = "error: a text that is not UTF-8 is not a text";
    let (pushed, whole) = (session(&path, true), session(&path, false));
    for query in [
        r#"t[s != "a"].id"#,
        r#"t[s = "a"].id"#,
        r#"count(t[s != "a"])"#,
        r#"u[s = "a"].id"#,
        "count(u[has_value(x)])",
        "min(t.s)",
        "max(u.s)",
    ] {
        let expected = json(&whole, query);
        let found = json(&pushed, query);
        assert!(expected.starts_with("error"), "{query}: {expected}");
        assert!(found.starts_with("error"), "{query}: {found} {error}");
    }
}

/// What a column's guard keeps in SQL is what its decoder reads as an error:
/// the guard says so of nothing else, for a filter nothing passes.
#[test]
fn guards_are_of_the_error_values() {
    use nql::package::testing::read;
    let values = [
        "NULL",
        "0",
        "1",
        "2",
        "9223372036854775807",
        "0.5",
        "1e20",
        "1e-30",
        "1e-50",
        "1e39",
        "1e300",
        "9e999",
        "''",
        "'a'",
        "'12'",
        "'2024-01-05'",
        "'2024-02-30'",
        "'2024-01-05 10:00:00'",
        "'2024-01-05T10:00:00.5Z'",
        "'10:30'",
        "'{\"a\":1}'",
        "'null'",
        "CAST(x'ff' AS TEXT)",
        "x'00'",
    ];
    let types = [
        "INTEGER",
        "REAL",
        "TEXT",
        "BLOB",
        "NUMERIC",
        "NUMERIC(10,2)",
        "BOOLEAN",
        "DATE",
        "DATETIME",
        "TIME",
        "UUID",
    ];
    let mut wrong = Vec::new();
    for declared in types {
        for (i, stored) in values.iter().enumerate() {
            let sql = format!(
                "CREATE TABLE t (id INTEGER PRIMARY KEY, c {declared});
                 INSERT INTO t VALUES (1, {stored});"
            );
            let path = file(&format!("guard-{i}"), &sql);
            let database = nql_sqlite::package()
                .open(Options::at(path.to_str().unwrap()), &Context::none())
                .unwrap();
            let link = database.ty.kind.as_struct().unwrap().link("t").unwrap();
            let t = Source {
                ty: link.ty.clone(),
                reader: link.reader.clone(),
            };
            let Value::Struct(row) = read(&t).unwrap().remove(0) else {
                panic!("a row")
            };
            let is_error = matches!(row[1], Value::Error(_));
            let record = nql::types::ty::struct_element(&t.ty);
            let ty = record.fields[1].ty.kind.as_primitive().unwrap().clone();
            let has = RowExpr::Call(
                "has_value".into(),
                vec![RowExpr::Field("c".to_string(), ty)],
                PrimitiveType::bool(),
            );
            let not = RowExpr::Call("not".into(), vec![has], PrimitiveType::bool());
            let request = Request {
                filter: vec![not],
                ..Request::default()
            };
            assert_eq!(t.reader.accept(&request), Accept::AtLeast);
            let kept = !nql::package::testing::read_with(&t, &request)
                .unwrap()
                .is_empty();
            let null = row[1] == Value::Null;
            // Datetimes written otherwise are kept too: they compare otherwise.
            let superset = declared == "DATETIME";
            let right = match superset {
                true => kept || !(is_error || null),
                false => kept == (is_error || null),
            };
            if !right {
                wrong.push(format!(
                    "{declared} {stored}: error {is_error}, kept {kept}"
                ));
            }
            std::fs::remove_file(&path).unwrap();
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// SQLite's dates are of the years 0000 to 9999; others would read as errors.
#[test]
fn the_writer_refuses_dates_that_sqlite_has_not() {
    let path = file("years", "");
    let write = |table: &str, ty: &str, value: Value| {
        let options = Options::at(path.to_str().unwrap()).with("table", table);
        let mut writer = nql_sqlite::package().create(options).unwrap();
        let written = writer
            .begin(&list(primitive(&PrimitiveType::new(ty))))
            .and_then(|()| writer.write(vec![value]))
            .and_then(|()| writer.finish());
        writer.abort();
        written.map_or_else(|e| e.0.to_string(), |_| "written".to_string())
    };
    let day = |text: &str| Value::Date(nql::types::time::parse_date(text).unwrap());
    let midnight = |text: &str| {
        let date = nql::types::time::parse_date(text).unwrap();
        Value::Timestamp(nql::types::time::Timestamp::from_date(date))
    };
    assert_eq!(write("a", "date", day("0000-01-01")), "written");
    assert_eq!(write("b", "timestamp", midnight("9999-12-31")), "written");
    for (i, text) in ["10000-01-01", "-0001-12-31"].iter().enumerate() {
        let text = if i == 0 {
            format!("+{text}")
        } else {
            text.to_string()
        };
        let found = write("c", "date", day(&text));
        assert!(found.contains("0000 to 9999"), "{found}");
        let found = write("d", "timestamp", midnight(&text));
        assert!(found.contains("0000 to 9999"), "{found}");
    }
}

/// Declared types as applications write them.
#[test]
fn declared_types() {
    let path = file(
        "declared",
        "CREATE TABLE t (id INTEGER PRIMARY KEY, j JSON, tm TIME, a DATETIME(6), b TIMESTAMP(3),
           c TIMESTAMP WITH TIME ZONE, u UUID, s STRING, e ENUM, v VARCHAR(20),
           n NUMERIC(10, 2), d DECIMAL, m MONEY, g GEOMETRY);
         INSERT INTO t VALUES (1, '{\"k\": [1, null]}', '10:30', '2024-01-05 10:00:00',
           '2024-01-05T10:00:00.5', '2024-01-05 10:00:00+02:00', 'abc', 'def', 'x', 'ghi',
           18.5, 2, '$5', 'p');
         INSERT INTO t (id, j) VALUES (2, 1);
         INSERT INTO t (id, j) VALUES (3, 'null');",
    );
    let session = session(&path, true);
    let schema = session.prepare("t").unwrap().ty().kind.clone();
    let printed = format!("{schema:?}");
    for expected in [
        "j\", ty: NqlType { kind: Primitive(dynamic), optional: true",
        "tm\", ty: NqlType { kind: Primitive(sqlite.time)",
        "a\", ty: NqlType { kind: Primitive(sqlite.datetime)",
        "b\", ty: NqlType { kind: Primitive(sqlite.datetime)",
        "c\", ty: NqlType { kind: Primitive(sqlite.datetime)",
        "u\", ty: NqlType { kind: Primitive(sqlite.text)",
        "s\", ty: NqlType { kind: Primitive(sqlite.text)",
        "e\", ty: NqlType { kind: Primitive(sqlite.text)",
        "v\", ty: NqlType { kind: Primitive(sqlite.text)",
        "n\", ty: NqlType { kind: Primitive(sqlite.`numeric(10,2)`)",
        "d\", ty: NqlType { kind: Primitive(sqlite.numeric)",
        "m\", ty: NqlType { kind: Primitive(sqlite.any)",
        "g\", ty: NqlType { kind: Primitive(sqlite.any)",
    ] {
        assert!(printed.contains(expected), "{expected}\n{printed}");
    }
    both(
        &path,
        &[
            (
                "t[0].{j, c, n, d, m}",
                r#"{"j":{"k":[1,null]},"c":"2024-01-05T08:00:00","n":18.50,"d":2,"m":"$5"}"#,
            ),
            ("t.j", r#"[{"k":[1,null]},1,null]"#),
            (r#"t[has_value(j)].id"#, "[1,2]"),
            (r#"t[u ?? "" = "abc"].id"#, "[1]"),
        ],
    );
}

/// A numeric column shows its declared scale where the number is exact at it.
#[test]
fn declared_scale() {
    let path = file(
        "scale",
        "CREATE TABLE t (id INTEGER PRIMARY KEY, n NUMERIC(10,2) NOT NULL);
         INSERT INTO t VALUES (1, 18.5), (2, 32), (3, 0.125);",
    );
    both(
        &path,
        &[
            ("t.n", "[18.50,32.00,0.125]"),
            ("max(t.n)", "32.00"),
            ("t[n > 18].id", "[1,2]"),
            ("sum(t[:2].n)", "50.50"),
        ],
    );
}

#[test]
fn a_broken_view_does_not_close_the_database() {
    let path = file(
        "views",
        "CREATE TABLE t (id INTEGER PRIMARY KEY, name TEXT);
         INSERT INTO t VALUES (1, 'a');
         CREATE TABLE gone (x);
         CREATE VIEW broken AS SELECT x FROM gone;
         DROP TABLE gone;
         CREATE VIEW mixed AS SELECT id, name FROM t UNION ALL SELECT name, id FROM t;
         CREATE VIEW over AS SELECT * FROM mixed;",
    );
    let session = session(&path, true);
    for view in ["mixed", "over"] {
        let ty = session.prepare(view).unwrap().ty().kind.clone();
        let printed = format!("{ty:?}");
        assert!(!printed.contains("sqlite.integer"), "{view}: {printed}");
    }
    both(
        &path,
        &[
            ("t.name", r#"["a"]"#),
            ("mixed.id", r#"[1,"a"]"#),
            ("over.name", r#"["a",1]"#),
        ],
    );
    let found = json(&session, "broken");
    assert!(found.starts_with("error"), "{found}");
}

#[test]
fn messages_say_where() {
    let path = file(
        "messages",
        "CREATE TABLE products (id INTEGER PRIMARY KEY, price NUMERIC NOT NULL, at DATE);
         INSERT INTO products VALUES (1, 'abc', 5);",
    );
    let session = session(&path, true);
    assert_eq!(
        json(&session, "products.price"),
        "error: products.price: 'abc' is not a numeric"
    );
    assert_eq!(
        json(&session, "products.at"),
        "error: products.at: 5 is not a date"
    );
    let found = json(&session, "sum(products.price)");
    assert!(
        found.contains("products.price: 'abc' is not a numeric"),
        "{found}"
    );
    let found = json(&session, "max(products.price)");
    assert!(
        found.contains("products.price: a value is not a numeric"),
        "{found}"
    );
}

/// In a UTF-16 database BINARY is not the order of code points, whatever the
/// column is declared.
#[test]
fn utf16_compares_no_texts_by_order() {
    let path = file(
        "utf16",
        "PRAGMA encoding = 'UTF-16le';
         CREATE TABLE t (id INTEGER PRIMARY KEY, s STRING, v TEXT);
         INSERT INTO t VALUES (1, 'a', 'a'), (2, 'ǿ', 'ǿ'), (3, 'Ā', 'Ā');",
    );
    both(
        &path,
        &[
            (r#"t[(s ?? "") < "b"].id"#, "[1]"),
            (r#"t[(v ?? "") < "b"].id"#, "[1]"),
        ],
    );
    let session = session(&path, true);
    let database = nql_sqlite::package()
        .open(Options::at(path.to_str().unwrap()), &Context::none())
        .unwrap();
    let link = database.ty.kind.as_struct().unwrap().link("t").unwrap();
    let record = nql::types::ty::struct_element(&link.ty);
    for name in ["s", "v"] {
        let field = record.fields.iter().find(|f| f.name == name).unwrap();
        let ty = field.ty.kind.as_primitive().unwrap().clone();
        let condition = RowExpr::Call(
            "<".into(),
            vec![
                RowExpr::Field(name.to_string(), ty.clone()),
                RowExpr::Literal(Value::Text("b".into()), ty),
            ],
            PrimitiveType::bool(),
        );
        let request = Request {
            filter: vec![condition],
            ..Request::default()
        };
        assert_eq!(link.reader.accept(&request), Accept::No, "{name}");
    }
    drop(session);
}

/// A later filter raises nothing for a row that an earlier one drops.
#[test]
fn a_chained_filter_sees_only_what_is_left() {
    let path = file(
        "chain",
        "CREATE TABLE t (id INTEGER PRIMARY KEY, k INTEGER);
         INSERT INTO t VALUES (1, 1), (2, 2), (3, 'zz');
         CREATE TABLE u (id INTEGER PRIMARY KEY, k INTEGER NOT NULL);
         INSERT INTO u VALUES (1, 1), (2, 2), (3, 'zz');",
    );
    both(
        &path,
        &[
            ("t[id < 3][k = 1].id", "[1]"),
            ("u[id < 3][k = 1].id", "[1]"),
            ("count(u[id < 3][k = 1])", "1"),
            // `false and error` is false, whichever side is which.
            ("u[id < 3 and k = 1].id", "[1]"),
            ("u[k = 1 and id < 3].id", "[1]"),
            (
                "u[k = 1 and id > 0].id",
                "error: u.k: 'zz' is not an integer",
            ),
        ],
    );
}

/// An aggregate request as the plan would offer it, over the table `t`.
fn fold(t: &Source, function: &str, operand: RowExpr, ty: &str, empty: Value) -> Value {
    let request = Request {
        aggregate: Some(vec![Aggregation {
            name: function.to_string(),
            function: function.into(),
            operand: Some(operand),
            ty: PrimitiveType::new(ty),
            empty,
        }]),
        ..Request::default()
    };
    assert_eq!(t.reader.accept(&request), Accept::Exactly, "{function}");
    let rows = t.reader.read(&[Vec::new()], &request, &Run::new()).unwrap();
    let Value::Struct(mut values) = rows.collect_rows().unwrap().remove(0) else {
        panic!("a struct")
    };
    values.remove(0)
}

#[test]
fn aggregates_skip_nulls() {
    let path = file(
        "nulls",
        "CREATE TABLE t (id INTEGER PRIMARY KEY, n INTEGER, b BOOLEAN);
         INSERT INTO t VALUES (1, 4, 1), (2, NULL, NULL), (3, 6, 0);
         CREATE TABLE none (id INTEGER PRIMARY KEY, n INTEGER, b BOOLEAN);
         CREATE TABLE odd (id INTEGER PRIMARY KEY, b BOOLEAN);
         INSERT INTO odd VALUES (1, 1), (2, 'x'), (3, 0);
         CREATE TABLE bad (id INTEGER PRIMARY KEY, b BOOLEAN);
         INSERT INTO bad VALUES (1, 0), (2, 7);",
    );
    let database = nql_sqlite::package()
        .open(Options::at(path.to_str().unwrap()), &Context::none())
        .unwrap();
    let table = |name: &str| {
        let link = database.ty.kind.as_struct().unwrap().link(name).unwrap();
        Source {
            ty: link.ty.clone(),
            reader: link.reader.clone(),
        }
    };
    let field = |name: &str, ty: &str| {
        let ty = match ty {
            "bool" => PrimitiveType::bool(),
            _ => {
                let t = table("t");
                let record = nql::types::ty::struct_element(&t.ty);
                record.fields[1].ty.kind.as_primitive().unwrap().clone()
            }
        };
        RowExpr::Field(name.to_string(), ty)
    };
    let (n, b) = (field("n", "int"), field("b", "bool"));
    let t = table("t");
    assert_eq!(
        fold(&t, "sum", n.clone(), "int", Value::Int(0)),
        Value::Int(10)
    );
    assert_eq!(
        fold(&t, "min", n.clone(), "int", Value::Null),
        Value::Int(4)
    );
    assert_eq!(
        fold(&t, "any", b.clone(), "bool", Value::Bool(false)),
        Value::Bool(true)
    );
    assert_eq!(
        fold(&t, "all", b.clone(), "bool", Value::Bool(true)),
        Value::Bool(false)
    );
    let none = table("none");
    assert_eq!(
        fold(&none, "sum", n.clone(), "int", Value::Int(0)),
        Value::Int(0)
    );
    assert_eq!(fold(&none, "max", n, "int", Value::Null), Value::Null);
    assert_eq!(
        fold(&none, "any", b.clone(), "bool", Value::Bool(false)),
        Value::Bool(false)
    );
    assert_eq!(
        fold(&none, "all", b.clone(), "bool", Value::Bool(true)),
        Value::Bool(true)
    );
    // A deciding element decides over an error.
    let odd = table("odd");
    assert_eq!(
        fold(&odd, "any", b.clone(), "bool", Value::Bool(false)),
        Value::Bool(true)
    );
    assert_eq!(
        fold(&odd, "all", b.clone(), "bool", Value::Bool(true)),
        Value::Bool(false)
    );
    let bad = table("bad");
    for (function, empty) in [("any", false), ("all", true)] {
        let found = fold(&bad, function, b.clone(), "bool", Value::Bool(empty));
        match function {
            "all" => assert_eq!(found, Value::Bool(false)),
            _ => assert!(matches!(found, Value::Error(_)), "{found:?}"),
        }
    }
}

/// A datetime with an offset compares otherwise in SQL, which `??` over the
/// comparison must not forget.
#[test]
fn a_coalesced_datetime_comparison_keeps_its_rows() {
    let path = file(
        "coalesce",
        "CREATE TABLE t (id INTEGER PRIMARY KEY, ts TIMESTAMP);
         INSERT INTO t VALUES (1, '2024-01-01 01:30:00+01:00'), (4, NULL);",
    );
    both(
        &path,
        &[
            (r#"t[(ts = "2024-01-01T00:30:00") ?? false].id"#, "[1]"),
            (
                r#"t[not ((ts != "2024-01-01T00:30:00") ?? true)].id"#,
                "[1]",
            ),
            (r#"any(t.((ts = "2024-01-01T00:30:00") ?? false))"#, "true"),
            (r#"count(t[(ts < "2024-01-01T01:00:00") ?? true])"#, "2"),
        ],
    );
}

/// Of a null and an error `and` is the error; of two filters the first drops
/// the row before the second sees it.
#[test]
fn a_null_beside_an_error_in_one_filter() {
    let path = file(
        "nullerror",
        "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER, day DATE);
         INSERT INTO t VALUES (1, NULL, 'bad'), (2, 1, '2024-01-01'), (3, 2, '2026-01-01');",
    );
    let error = "error: t.day: 'bad' is not a date";
    both(
        &path,
        &[
            (r#"t[a = 1 and day < "2025-01-01"].id"#, error),
            (r#"t[day < "2025-01-01" and a = 1].id"#, error),
            (r#"count(t[a = 1 and day < "2025-01-01"])"#, error),
            (r#"t[a = 1][day < "2025-01-01"].id"#, "[2]"),
            (r#"count(t[a = 1][day < "2025-01-01"])"#, "1"),
            (r#"t[id > 1 and a = 1].id"#, "[2]"),
        ],
    );
}
