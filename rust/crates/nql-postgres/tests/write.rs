//! Writing results to a table and reading them back.

mod support;

use nql::package::prelude::*;
use nql::package::testing::read;
use nql::types::time::Timestamp;
use nql::types::ty::struct_element;
use nql::types::value::Object;
use support::{table, TestDatabase};

fn standard(name: &str) -> NqlType {
    primitive(&PrimitiveType::new(name))
}

fn write(db: &TestDatabase, mode: &str, ty: &NqlType, rows: Vec<Value>) -> Result<Written> {
    let options = Options::at(&db.url).with("table", "out").with("mode", mode);
    let mut writer = nql_postgres::package().create(options)?;
    writer.begin(ty)?;
    // In two batches.
    let (first, rest) = rows.split_at(rows.len() / 2);
    let written = writer
        .write(first.to_vec())
        .and_then(|()| writer.write(rest.to_vec()))
        .and_then(|()| writer.finish());
    if written.is_err() {
        writer.abort();
    }
    written
}

#[test]
fn modes_types_and_failures() {
    let Some(db) = TestDatabase::new("write", "") else {
        return;
    };
    let line = record("line", vec![field("n", standard("int"))]).ty();
    let ty = list(
        record(
            "row",
            vec![
                field("id", standard("int")),
                field("name", optional(standard("text"))),
                field("ratio", standard("float")),
                field("price", standard("decimal")),
                field("ok", standard("bool")),
                field("raw", standard("bytes")),
                field("day", standard("date")),
                field("at", standard("timestamp")),
                field("any", standard("dynamic")),
                field("lines", list(line)),
            ],
        )
        .ty(),
    );
    let text = |s: &str| Value::Text(s.into());
    let row = |id: i64, name: Value| {
        Value::Struct(vec![
            Value::Int(id),
            name,
            Value::Float(f64::NAN),
            Value::Decimal("12345678901234567890.50".parse().unwrap()),
            Value::Bool(true),
            Value::Bytes([0, 92, 255][..].into()),
            Value::Date(19782),
            Value::Timestamp(Timestamp {
                secs: 86_400,
                nanos: 500_000_000,
            }),
            Value::Object(std::sync::Arc::new(Object::from_pairs([(
                "k\"",
                Value::Int(1),
            )]))),
            Value::List(vec![Value::Struct(vec![Value::Int(1)])]),
        ])
    };
    let rows = vec![row(1, text("a\\N\t\r\nb é😀")), row(2, Value::Null)];
    assert_eq!(write(&db, "create", &ty, rows.clone()).unwrap().rows, 2);

    let back = read(&table(&db.open(), "out")).unwrap();
    let Value::Struct(first) = &back[0] else {
        panic!()
    };
    assert_eq!(first[1], text("a\\N\t\r\nb é😀"));
    assert!(matches!(first[2], Value::Float(x) if x.is_nan()));
    let Value::Struct(given) = &rows[0] else {
        panic!()
    };
    for i in [0, 3, 4, 5, 6, 7, 8] {
        assert_eq!(first[i], given[i], "column {i}");
    }
    // Nested values are JSON.
    assert_eq!(
        first[9],
        Value::List(vec![Value::Object(std::sync::Arc::new(
            Object::from_pairs([("n", Value::Int(1))])
        ))])
    );
    assert!(matches!(&back[1], Value::Struct(v) if v[1] == Value::Null));

    let error = write(&db, "create", &ty, rows.clone()).unwrap_err();
    assert!(error.0.contains("already exists"), "{error}");
    write(&db, "append", &ty, rows.clone()).unwrap();
    let count = || -> i64 {
        db.client()
            .query_one("SELECT count(*) FROM out", &[])
            .unwrap()
            .get(0)
    };
    assert_eq!(count(), 4);
    let bad = vec![row(3, Value::Null), row(4, Value::Error("boom".into()))];
    let error = write(&db, "replace", &ty, bad).unwrap_err();
    assert!(error.0.contains("row 2, column 'name': boom"), "{error}");
    assert_eq!(count(), 4);
    write(&db, "replace", &ty, rows[..1].to_vec()).unwrap();
    assert_eq!(count(), 1);
}

#[test]
fn a_database_s_types_are_written_back() {
    let sql = "CREATE TABLE source (a int2 PRIMARY KEY, b numeric(10,2), c varchar(7), \
               d uuid, e interval, f timestamptz, g float4);
               INSERT INTO source VALUES (1, 2.5, 'é', \
               '12345678-9abc-def0-1234-56789abcdef0', '1 day', '2024-01-01 00:00Z', 0.1);";
    let Some(db) = TestDatabase::new("writeback", sql) else {
        return;
    };
    let source = table(&db.open(), "source");
    let rows = read(&source).unwrap();
    write(&db, "create", &source.ty, rows.clone()).unwrap();
    let out = table(&db.open(), "out");
    assert_eq!(read(&out).unwrap(), rows);
    let fields = |source: &Source| struct_element(&source.ty).fields.clone();
    assert_eq!(fields(&out), fields(&source));
}

#[test]
fn a_session_replaces_the_table_it_reads() {
    let setup = "CREATE TABLE t (n int8 NOT NULL); INSERT INTO t VALUES (1), (2);";
    let Some(db) = TestDatabase::new("replace_read", setup) else {
        return;
    };
    let mut session = nql::session::Session::new().with(nql_postgres::package());
    session
        .open_location(None, &db.url, Options::new())
        .unwrap();
    let options = Options::at(&db.url)
        .with("table", "t")
        .with("mode", "replace");
    let mut writer = nql_postgres::package().create(options).unwrap();
    let prepared = session.prepare("t.{m: n * 10}").unwrap();
    assert_eq!(prepared.write_to(writer.as_mut()).unwrap().rows, 2);
    let sum: i64 = db
        .client()
        .query_one("SELECT sum(m)::int8 FROM t", &[])
        .unwrap()
        .get(0);
    assert_eq!(sum, 30);
}
