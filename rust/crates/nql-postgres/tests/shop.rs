//! The documentation's data set and every type, read from Postgres.

mod support;

use nql::package::prelude::*;
use nql::package::testing::{follow, read};
use nql::types::ty::struct_element;
use nql::types::value::Object;
use support::{links, table, TestDatabase};

#[test]
fn shop() {
    let Some(db) = TestDatabase::new("shop", include_str!("../../../examples/shop.sql")) else {
        return;
    };
    let database = db.open();
    let customers = table(&database, "customers");
    let orders = table(&database, "orders");
    let employees = table(&database, "employees");
    assert_eq!(links(&customers), ["orders"]);
    assert_eq!(links(&orders), ["customer", "order_items"]);
    assert_eq!(links(&employees), ["manager", "employees_by_manager"]);
    for name in [
        "customers",
        "products",
        "employees",
        "orders",
        "order_items",
    ] {
        read(&table(&database, name)).unwrap();
    }
    let rows = read(&customers).unwrap();
    let found = follow(&customers.ty, &rows, "orders").unwrap();
    let counts: Vec<usize> = found.iter().map(Vec::len).collect();
    assert_eq!(counts, [3, 2, 2, 1, 2, 0]);
    let staff = read(&employees).unwrap();
    let managers = follow(&employees.ty, &staff, "manager").unwrap();
    assert!(managers[0].is_empty());
    assert_eq!(managers[3].len(), 1);
    let link = struct_element(&customers.ty).link("orders").unwrap();
    let request = Request {
        by: link.to.clone(),
        aggregate: Some(vec![nql::package::Aggregation {
            name: "n".to_string(),
            function: "count".into(),
            operand: None,
            ty: PrimitiveType::new("int"),
            empty: Value::Null,
        }]),
        ..Request::default()
    };
    assert_eq!(link.reader.accept(&request), Accept::Exactly);
    assert_eq!(
        link.reader.describe(&request),
        "SELECT nq_key, count(*) FROM (SELECT k.ord - 1 AS nq_key FROM \
         unnest($1::text[]::int8[]) WITH ORDINALITY AS k(k0, ord) JOIN \"public\".\"orders\" \
         AS t ON t.\"customer_id\" = k.k0) AS q GROUP BY nq_key"
    );
}

const TYPES: &str = "
CREATE TYPE mood AS ENUM ('happy', 'sad', 'Ærlig');
CREATE TYPE point3 AS (x int4, y numeric(6,2), label text, at timestamptz, m mood, tags text[]);
CREATE TYPE span AS (during interval, n int4);
CREATE DOMAIN positive AS int4 NOT NULL CHECK (VALUE > 0);
CREATE COLLATION nocase (provider = icu, locale = 'und-u-ks-level2', deterministic = false);
CREATE TABLE every (
  id int2 PRIMARY KEY, i4 int4, i8 int8, n numeric, n2 numeric(10,2), f4 float4, f8 float8,
  t text, v varchar(5), c char(4), ci text COLLATE nocase, b bool, by bytea, d date,
  ts timestamp, tz timestamptz, tm time, iv interval, u uuid, ip inet, j json, jb jsonb,
  m mood, arr int4[], arrt time[], p point3, ps point3[], s span, pos positive, money money
);
INSERT INTO every VALUES (
  1, -2147483648, 9223372036854775807, 12345678901234567890.123456789, 12.50, 0.1, 'NaN',
  'héllo😀', 'abc', 'ab', 'MiXeD', true, '\\x00ff', '2024-02-29', '1969-12-31 23:59:59.999999',
  '2024-01-01 12:00:00+02', '13:14:15.5', '1 day 2 hours', '12345678-9abc-def0-1234-56789abcdef0',
  '10.0.0.1', '{\"b\": 1, \"a\": [null, 1.5, \"x\", 18446744073709551615]}', 'null', 'Ærlig',
  '{1,NULL,3}', '{\"01:02:03\"}', ROW(1, 2.5, 'x,y', '2000-01-01Z', 'sad', '{a,NULL}'),
  ARRAY[ROW(2, NULL, NULL, NULL, NULL, NULL)::point3, NULL], ROW('1 month', 3), 5, 1.25);
INSERT INTO every (id, n, n2, f4, d, ts, tz, arr, pos) VALUES (
  2, 'NaN', 'NaN', '-Infinity', 'infinity', '-infinity', 'infinity', '{{1,2},{3,4}}', 1);
INSERT INTO every (id, n, arr, pos) VALUES (3, 1e39, '{}', 1);
CREATE VIEW seen AS SELECT id, t FROM every;
";

#[test]
fn every_type() {
    let Some(db) = TestDatabase::new("types", TYPES) else {
        return;
    };
    let database = db.open();
    let every = table(&database, "every");
    let rows = read(&every).unwrap();
    let fields = &struct_element(&every.ty).fields;
    let value = |row: usize, name: &str| {
        let Value::Struct(values) = &rows[row] else {
            panic!("a struct")
        };
        values[fields.iter().position(|f| f.name == name).unwrap()].clone()
    };
    let named = |name: &str| {
        let field = fields.iter().find(|f| f.name == name).unwrap();
        format!(
            "{:?}{}",
            field.ty.kind,
            if field.ty.optional { "?" } else { "" }
        )
    };
    let text = |s: &str| Value::Text(s.into());
    let decimal = |s: &str| Value::Decimal(s.parse().unwrap());
    assert!(named("n2").contains("postgres.`numeric(10,2)`"));
    assert!(named("pos").contains("postgres.int4"));
    assert!(!named("pos").ends_with('?'));
    assert!(named("money").contains("postgres.money"));
    assert_eq!(value(0, "i4"), Value::Int(-2147483648));
    assert_eq!(value(0, "n"), decimal("12345678901234567890.123456789"));
    assert_eq!(value(0, "n2"), decimal("12.50"));
    assert_eq!(value(0, "c"), text("ab  "));
    assert_eq!(value(0, "d"), Value::Date(19782));
    assert_eq!(value(0, "by"), Value::Bytes([0, 255][..].into()));
    assert_eq!(value(0, "tm"), text("13:14:15.5"));
    assert_eq!(value(0, "iv"), text("1 day 02:00:00"));
    assert_eq!(value(0, "u"), text("12345678-9abc-def0-1234-56789abcdef0"));
    assert_eq!(value(0, "ip"), text("10.0.0.1/32"));
    assert_eq!(value(0, "m"), text("Ærlig"));
    assert_eq!(value(0, "jb"), Value::Null);
    assert_eq!(
        value(0, "j"),
        Value::Object(std::sync::Arc::new(Object::from_pairs([
            ("b", Value::Int(1)),
            (
                "a",
                Value::List(vec![
                    Value::Null,
                    Value::Float(1.5),
                    text("x"),
                    decimal("18446744073709551615"),
                ])
            ),
        ])))
    );
    assert_eq!(
        value(0, "arr"),
        Value::List(vec![Value::Int(1), Value::Null, Value::Int(3)])
    );
    assert_eq!(value(0, "arrt"), Value::List(vec![text("01:02:03")]));
    assert_eq!(
        value(0, "p"),
        Value::Struct(vec![
            Value::Int(1),
            decimal("2.50"),
            text("x,y"),
            Value::Timestamp(nql::types::time::Timestamp {
                secs: 946_684_800,
                nanos: 0
            }),
            text("sad"),
            Value::List(vec![text("a"), Value::Null]),
        ])
    );
    let Value::List(points) = value(0, "ps") else {
        panic!("a list")
    };
    assert_eq!(points.len(), 2);
    assert_eq!(points[1], Value::Null);
    // A composite with a field that is not read in binary is its text.
    assert_eq!(value(0, "s"), text("(\"1 mon\",3)"));
    for name in ["n", "n2", "d", "ts", "tz", "arr"] {
        assert!(matches!(value(1, name), Value::Error(_)), "{name}");
    }
    assert_eq!(value(1, "f4"), Value::Float(f64::NEG_INFINITY));
    assert!(matches!(value(2, "n"), Value::Error(_)));
    assert_eq!(value(2, "arr"), Value::List(vec![]));
    assert_eq!(links(&every), Vec::<String>::new());
    assert_eq!(read(&table(&database, "seen")).unwrap().len(), 3);
}

#[test]
fn rows_stream_from_a_cursor() {
    let sql = "CREATE TABLE t (id int4 PRIMARY KEY);
               INSERT INTO t SELECT generate_series(1, 10000);";
    let Some(db) = TestDatabase::new("stream", sql) else {
        return;
    };
    let t = table(&db.open(), "t");
    let read = |run: &Run| {
        t.reader
            .read(&[Vec::new()], &Request::default(), run)
            .unwrap()
    };
    let locks = || -> i64 {
        db.client()
            .query_one(
                "SELECT count(*) FROM pg_stat_activity WHERE datname = current_database() \
                 AND state = 'idle in transaction'",
                &[],
            )
            .unwrap()
            .get(0)
    };

    // Two cursors at once, over one snapshot, with a statement between.
    let run = Run::new();
    let mut first = read(&run);
    assert_eq!(first.next().unwrap().unwrap().len(), 4096);
    db.client()
        .batch_execute("INSERT INTO t VALUES (10001)")
        .unwrap();
    let second = read(&run).collect_rows().unwrap();
    assert_eq!(second.len(), 10_000);
    assert_eq!(locks(), 1);
    let rest: usize = first.map(|batch| batch.unwrap().len()).sum();
    assert_eq!(rest, 10_000 - 4096);
    run.end();
    assert_eq!(locks(), 0);

    // Dropped halfway, and then cancelled.
    let mut half = read(&Run::new());
    half.next();
    drop(half);
    assert_eq!(locks(), 0);
    let run = Run::new();
    let mut cancelled = read(&run);
    cancelled.next().unwrap().unwrap();
    run.cancel();
    assert_eq!(
        cancelled.next().unwrap().unwrap_err(),
        PackageError::cancelled()
    );
    assert!(cancelled.next().is_none());
    drop(cancelled);
    run.end();
    assert_eq!(locks(), 0);
}

/// The query reads the table that its result replaces.
#[test]
fn a_table_is_replaced_by_a_query_of_itself() {
    let sql = "CREATE TABLE t (id int4 PRIMARY KEY);
               INSERT INTO t SELECT generate_series(1, 10000);";
    let Some(db) = TestDatabase::new("replace", sql) else {
        return;
    };
    let mut session = nql::session::Session::new().with(nql_postgres::package());
    session
        .open_location(None, &db.url, Options::new())
        .unwrap();
    let prepared = session.prepare("t").unwrap();
    let options = Options::at(&db.url)
        .with("table", "t")
        .with("mode", "replace");
    let mut writer = nql_postgres::package().create(options).unwrap();
    let written = prepared.write_to(writer.as_mut()).unwrap();
    assert_eq!(written.rows, 10_000);
    let count: i64 = db
        .client()
        .query_one("SELECT count(*) FROM t", &[])
        .unwrap()
        .get(0);
    assert_eq!(count, 10_000);
}

#[test]
fn the_reads_of_a_run_see_one_snapshot() {
    let setup = "CREATE TABLE t (n int8 NOT NULL); INSERT INTO t VALUES (1), (2);";
    let Some(db) = TestDatabase::new("snapshot", setup) else {
        return;
    };
    let t = table(&db.open(), "t");
    let count = |run: &Run| {
        t.reader
            .read(&[Vec::new()], &Request::default(), run)
            .unwrap()
            .collect_rows()
            .unwrap()
            .len()
    };
    let run = Run::new();
    assert_eq!(count(&run), 2);
    db.client()
        .batch_execute("INSERT INTO t VALUES (3)")
        .unwrap();
    assert_eq!(count(&run), 2);
    assert_eq!(count(&Run::new()), 3);
    // The run's end lets go of its locks.
    run.end();
    db.client()
        .batch_execute("SET lock_timeout = '2s'; DROP TABLE t")
        .unwrap();
}

#[test]
fn rows_come_in_the_order_of_the_primary_key_as_nql_orders_it() {
    let Some(db) = TestDatabase::new(
        "key_order",
        "CREATE TYPE size AS ENUM ('small', 'large');
         CREATE TABLE t (word text COLLATE \"en-x-icu\", size size, PRIMARY KEY (word, size));
         INSERT INTO t VALUES ('b', 'small'), ('a', 'large'), ('a', 'small'), ('B', 'small'),
           ('ä', 'small'), ('Z', 'small');",
    ) else {
        return;
    };
    let rows = read(&table(&db.open(), "t")).unwrap();
    let found: Vec<String> = rows
        .iter()
        .map(|row| match row {
            Value::Struct(values) => format!("{:?} {:?}", values[0], values[1]),
            other => panic!("{other:?}"),
        })
        .collect();
    let wanted = [
        ("B", "small"),
        ("Z", "small"),
        ("a", "small"),
        ("a", "large"),
        ("b", "small"),
        ("ä", "small"),
    ]
    .map(|(word, size)| {
        let text = |s: &str| Value::Text(s.into());
        format!("{:?} {:?}", text(word), text(size))
    });
    assert_eq!(found, wanted);
}

/// A read that is over, its run too, holds no lock: what drops or cancels it
/// may replace the table at once.
#[test]
fn a_read_that_is_over_has_let_go_of_the_table() {
    // No autovacuum, whose lock would be taken for a reader's.
    let sql = "CREATE TABLE t (id int4 PRIMARY KEY) WITH (autovacuum_enabled = false);
               INSERT INTO t SELECT generate_series(1, 20000);";
    let Some(db) = TestDatabase::new("release", sql) else {
        return;
    };
    let t = table(&db.open(), "t");
    let mut other = db.client();
    let mut locked = || {
        other
            .batch_execute("BEGIN; LOCK TABLE t IN ACCESS EXCLUSIVE MODE NOWAIT; ROLLBACK")
            .map_err(|_| other.batch_execute("ROLLBACK").unwrap())
            .is_err()
    };
    let read = |run: &Run| {
        t.reader
            .read(&[Vec::new()], &Request::default(), run)
            .unwrap()
    };
    let mut times = 0;
    for _ in 0..20 {
        let mut half = read(&Run::new());
        half.next().unwrap().unwrap();
        drop(half);
        times += usize::from(locked());

        let run = Run::new();
        let mut stopped = read(&run);
        stopped.next().unwrap().unwrap();
        run.cancel();
        assert!(stopped.next().unwrap().is_err());
        run.end();
        times += usize::from(locked());

        let run = Run::new();
        assert_eq!(read(&run).collect_rows().unwrap().len(), 20_000);
        run.end();
        times += usize::from(locked());
    }
    assert_eq!(times, 0, "times the table was still locked, of 60");
}

#[test]
fn a_databases_enum_is_named_once_it_is_open() {
    let setup = "CREATE TYPE mood AS ENUM ('happy', 'sad');
                 CREATE TABLE t (m mood NOT NULL); INSERT INTO t VALUES ('happy');";
    let Some(db) = TestDatabase::new("named", setup) else {
        return;
    };
    let mut session = nql::session::Session::new().with(nql_postgres::package());
    let query = "db.t.(m = \"happy\"::(postgres.mood))";
    let error = session.parse_type("postgres.mood").unwrap_err();
    assert!(
        error.message.starts_with("no type 'mood'"),
        "{}",
        error.message
    );
    session
        .open_location(Some("db"), &db.url, Options::new())
        .unwrap();
    let prepared = session.prepare(query).unwrap();
    assert_eq!(
        prepared.run().unwrap(),
        Value::List(vec![Value::Bool(true)])
    );
    let row = session.parse_type("struct(m: postgres.mood)").unwrap();
    assert_eq!(
        nql::types::syntax::cast_target_syntax(&row),
        "struct(m: postgres.mood)"
    );
}
