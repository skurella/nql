//! What a review found, each as a query or a read that went wrong.

mod support;

use nql::package::prelude::*;
use nql::package::Aggregation;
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

/// D19: an enum is ordered as it is declared, pushed or not.
#[test]
fn enums_are_ordered_as_declared() {
    // Declared in an order that is not that of the texts.
    let sql = r#"CREATE TYPE mood AS ENUM ('sad', 'ok', 'happy', 'Ecstatic');
        CREATE SCHEMA other;
        CREATE TYPE other."Size" AS ENUM ('s', 'm', 'l');
        CREATE DOMAIN calm AS mood CHECK (VALUE <> 'Ecstatic');
        CREATE TABLE t (id int PRIMARY KEY, m mood NOT NULL, size other."Size" NOT NULL,
                        c calm, name text NOT NULL);
        INSERT INTO t VALUES (1, 'happy', 'l', 'ok', 'happy'), (2, 'sad', 's', NULL, 'z'),
          (3, 'Ecstatic', 'm', 'sad', 'a'), (4, 'ok', 'l', 'happy', 'ok');"#;
    let Some(db) = TestDatabase::new("enums", sql) else {
        return;
    };
    both(
        &db,
        &[
            ("max(t.m)", r#""Ecstatic""#),
            ("min(t.m)", r#""sad""#),
            (r#"t[m < "happy"].id"#, "[2,4]"),
            (r#"t[m >= "happy"].id"#, "[1,3]"),
            (r#"t["ok" < m].id"#, "[1,3]"),
            (r#"count(t[m > "sad"])"#, "3"),
            (r#"t[m = "ok"].id"#, "[4]"),
            ("sort(t, by: {c}).id", "[3,1,4,2]"),
            ("sort(t, by: {m}).id", "[2,4,1,3]"),
            ("sort(t, by: {m: desc(m)}).id", "[3,1,4,2]"),
            ("sort(t, by: {size})[0].id", "2"),
            ("max(t.size)", r#""l""#),
            (r#"t[size > "s"].id"#, "[1,3,4]"),
            // A text function and a text beside it compare the texts.
            (r#"t[starts_with(m, "h")].id"#, "[1]"),
            ("t[m = name].id", "[1,4]"),
            // With a text column the two compare as texts.
            ("t[m < name].id", "[2,3]"),
        ],
    );
}

/// Databases that are not in UTF-8: what their texts compare as is not what
/// Rust's strings do, so nothing is pushed that could differ.
#[test]
fn databases_that_are_not_utf8() {
    let sql = "CREATE TABLE t (id int PRIMARY KEY, s text NOT NULL);
               INSERT INTO t VALUES (1, 'a'), (2, 'é');";
    let Some(latin) = TestDatabase::encoded("latin1", "LATIN1", sql) else {
        return;
    };
    both(
        &latin,
        &[
            // LATIN1 has no euro sign, and the query is no error.
            (r#"t[s = "€"].id"#, "[]"),
            (r#"t[s != "€"].id"#, "[1,2]"),
            (r#"t[s = "é"].id"#, "[2]"),
        ],
    );
    let sql = "CREATE TABLE p (name text PRIMARY KEY);
               INSERT INTO p VALUES ('a'), (E'\\xff');
               CREATE TABLE t (id int PRIMARY KEY, s text NOT NULL REFERENCES p);
               INSERT INTO t VALUES (1, 'a'), (2, E'\\xff');";
    let Some(ascii) = TestDatabase::encoded("ascii", "SQL_ASCII", sql) else {
        return;
    };
    let (pushed, whole) = (session(&ascii, true), session(&ascii, false));
    for query in [
        r#"t[s != "a"].id"#,
        r#"count(t[s != "b"])"#,
        "max(t.s)",
        "t.p.name",
    ] {
        let expected = json(&whole, query);
        let found = json(&pushed, query);
        assert!(expected.starts_with("error"), "{query}: {expected}");
        assert!(found.starts_with("error"), "{query}: {found}");
    }
}

/// Writes `rows`, a list of `ty`, to the table `table`, and gives the error.
fn refused(db: &TestDatabase, table: &str, ty: NqlType, rows: Vec<Value>) -> String {
    let options = Options::at(&db.url).with("table", table);
    let mut writer = nql_postgres::package().create(options).unwrap();
    let written = writer
        .begin(&ty)
        .and_then(|()| writer.write(rows))
        .and_then(|()| writer.finish());
    writer.abort();
    written.map_or_else(|e| e.0.to_string(), |_| "written".to_string())
}

#[test]
fn the_writer_refuses_what_postgres_would_change() {
    let Some(db) = TestDatabase::new("refuses", "") else {
        return;
    };
    let int = primitive(&PrimitiveType::new("int"));
    // Postgres cuts a name to 63 bytes without a word.
    let long = "é".repeat(32);
    let found = refused(&db, &long, list(int.clone()), vec![Value::Int(1)]);
    assert!(found.contains("63 bytes"), "{found}");
    let row = list(record("r", vec![field(&long, int.clone())]).ty());
    let found = refused(&db, "t", row, vec![Value::Struct(vec![Value::Int(1)])]);
    assert!(found.contains("63 bytes"), "{found}");
    assert_eq!(refused(&db, &"a".repeat(63), list(int), vec![]), "written");
    // And rounds what it cannot hold of a second.
    let at = list(primitive(&PrimitiveType::new("timestamp")));
    let time = |nanos| {
        vec![Value::Timestamp(nql::types::time::Timestamp {
            secs: 0,
            nanos,
        })]
    };
    let found = refused(&db, "nanos", at.clone(), time(1_500));
    assert!(found.contains("microsecond"), "{found}");
    assert_eq!(refused(&db, "micros", at, time(1_000)), "written");
}

#[test]
fn messages_say_where() {
    let sql = "CREATE TABLE products (id int PRIMARY KEY, price numeric NOT NULL, on_sale date[]);
               INSERT INTO products VALUES (1, 'NaN', ARRAY['infinity'::date]);";
    let Some(db) = TestDatabase::new("messages", sql) else {
        return;
    };
    let session = session(&db, true);
    for (query, expected) in [
        (
            "products.price",
            "error: products.price: NaN is not a numeric",
        ),
        ("max(products.price)", "error: execution"),
        (
            "products.on_sale",
            "error: products.on_sale: infinity is not a date",
        ),
    ] {
        let found = json(&session, query);
        let found = found.replace("error: max: ", "error: ");
        if expected == "error: execution" {
            assert!(
                found.contains("products.price: a value is not a numeric"),
                "{found}"
            );
        } else {
            assert_eq!(found, expected);
        }
    }

    let open = |options: Options| match nql_postgres::package().open(options, &Context::none()) {
        Ok(_) => panic!("it opened"),
        Err(error) => error.0,
    };
    let found = open(Options::at(&db.url).with("schema", "nope"));
    assert!(found.contains("has no schema 'nope'"), "{found}");
    let server = db.url.rsplit_once('/').unwrap().0;
    let server = server.replace("nql@", "nql:hunter2@");
    for url in [
        format!("{server}/nql_test_absent"),
        "postgres://nql:hunter2@localhost:1/nql_test_absent".to_string(),
        "host=localhost port=1 user=nql password=hunter2 dbname=nql_test_absent".to_string(),
        "postgres://nql:hunter2@localhost:nope/nql_test_absent".to_string(),
    ] {
        let found = open(Options::at(&url));
        assert!(!found.contains("hunter2"), "{found}");
        if !url.contains(":nope") {
            assert!(found.contains("'nql_test_absent' on localhost:"), "{found}");
        }
    }
}

#[test]
fn a_chained_filter_sees_only_what_is_left() {
    let sql = "CREATE TABLE t (id int PRIMARY KEY, at timestamp NOT NULL);
               INSERT INTO t VALUES (1, '2024-01-01'), (2, '2024-01-02'),
                 (3, '2024-01-01'), (4, 'infinity');";
    let Some(db) = TestDatabase::new("chain", sql) else {
        return;
    };
    both(
        &db,
        &[
            (r#"t[id != 4][at = "2024-01-01"].id"#, "[1,3]"),
            (r#"count(t[id != 4][at = "2024-01-01"])"#, "2"),
            (r#"t[id != 4 and at = "2024-01-01"].id"#, "[1,3]"),
            (r#"t[at = "2024-01-01" and id != 4].id"#, "[1,3]"),
            (
                r#"t[at = "2024-01-01"].id"#,
                "error: t.at: infinity is not a timestamp",
            ),
        ],
    );
}

/// Floats order in Postgres as in NQL, NaN after every number, so that a sort,
/// `min` and `max` are pushed.
#[test]
fn floats_are_ordered_with_nan_last() {
    let sql = "CREATE TABLE t (id int PRIMARY KEY, f float8, g float4 NOT NULL);
        INSERT INTO t VALUES (1, 'NaN', 1.5), (2, 'Infinity', 'NaN'), (3, -1, '-Infinity'),
          (4, NULL, 0), (5, 'NaN', 2);";
    let Some(db) = TestDatabase::new("floats", sql) else {
        return;
    };
    both(
        &db,
        &[
            ("sort(t, by: {f}).id", "[3,2,1,5,4]"),
            ("sort(t, by: {f: desc(f)}).id", "[4,1,5,2,3]"),
            ("sort(t, by: {g})[:2].id", "[3,4]"),
            ("max(t.g)", r#""NaN""#),
            ("min(t.g)", r#""-inf""#),
        ],
    );
    let session = session(&db, true);
    let plan = session.prepare("sort(t, by: {f}).id").unwrap().explain();
    assert!(plan.contains("ORDER BY t.\"f\" ASC NULLS LAST"), "{plan}");
}

/// NQL rounds a decimal sum that 38 digits do not hold, one addition at a
/// time, so only a column whose sums cannot need that is summed by Postgres.
#[test]
fn only_sums_that_cannot_round_are_pushed() {
    let sql = "CREATE TABLE t (id int PRIMARY KEY, wide numeric, money numeric(10,2));
               INSERT INTO t VALUES (1, 99999999999999999999999999999999999999, 1.50),
                 (2, 0.5, NULL), (3, 1, 2);";
    let Some(db) = TestDatabase::new("sums", sql) else {
        return;
    };
    both(&db, &[("sum(t.money)", "3.50")]);
    let t = table(&db.open(), "t");
    let record = nql::types::ty::struct_element(&t.ty);
    let accept = |name: &str| {
        let field = record.fields.iter().find(|f| f.name == name).unwrap();
        let ty = field.ty.kind.as_primitive().unwrap().clone();
        t.reader.accept(&Request {
            aggregate: Some(vec![Aggregation {
                name: "sum".to_string(),
                function: "sum".into(),
                operand: Some(RowExpr::Field(name.to_string(), ty)),
                ty: PrimitiveType::new("decimal"),
                empty: Value::Int(0),
            }]),
            ..Request::default()
        })
    };
    assert_eq!(accept("wide"), Accept::No);
    assert_eq!(accept("money"), Accept::Exactly);
}
