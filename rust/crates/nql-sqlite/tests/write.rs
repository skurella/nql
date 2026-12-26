//! Writing results to a file and reading them back.

use std::path::{Path, PathBuf};

use nql::package::prelude::*;
use nql::package::testing::read;
use nql::types::time::Timestamp;

fn path(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("nql-{}-{name}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    path
}

fn standard(name: &str) -> NqlType {
    primitive(&PrimitiveType::new(name))
}

fn result_type() -> NqlType {
    let tags = list(standard("text"));
    let line = record("line", vec![field("n", standard("int"))]).ty();
    list(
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
                field("tags", tags),
                field("lines", list(line)),
            ],
        )
        .ty(),
    )
}

fn row(id: i64, name: Value) -> Value {
    let text = |s: &str| Value::Text(s.into());
    Value::Struct(vec![
        Value::Int(id),
        name,
        Value::Float(f64::INFINITY),
        Value::Decimal("12.50".parse().unwrap()),
        Value::Bool(true),
        Value::Bytes([0, 255][..].into()),
        Value::Date(19782),
        Value::Timestamp(Timestamp {
            secs: 86_400,
            nanos: 500_000_000,
        }),
        Value::List(vec![text("a\"b"), text("é")]),
        Value::List(vec![Value::Struct(vec![Value::Int(1)])]),
    ])
}

fn write(path: &Path, mode: &str, ty: &NqlType, rows: Vec<Value>) -> Result<Written> {
    let options = Options::at(path.to_str().unwrap())
        .with("table", "out")
        .with("mode", mode);
    let mut writer = nql_sqlite::package().create(options)?;
    writer.begin(ty)?;
    let written = writer.write(rows).and_then(|()| writer.finish());
    if written.is_err() {
        writer.abort();
    }
    written
}

fn read_out(path: &Path) -> Vec<Value> {
    let database = nql_sqlite::package()
        .open(Options::at(path.to_str().unwrap()), &Context::none())
        .unwrap();
    let link = database.ty.kind.as_struct().unwrap().link("out").unwrap();
    read(&Source {
        ty: link.ty.clone(),
        reader: link.reader.clone(),
    })
    .unwrap()
}

#[test]
fn modes_types_and_failures() {
    let path = path("write");
    let ty = result_type();
    let rows = vec![row(1, Value::Text("x\ty\nz".into())), row(2, Value::Null)];
    assert_eq!(write(&path, "create", &ty, rows.clone()).unwrap().rows, 2);
    let text = |s: &str| Value::Text(s.into());
    let Value::Struct(back) = &read_out(&path)[0] else {
        panic!()
    };
    assert_eq!(
        back[..],
        [
            Value::Int(1),
            text("x\ty\nz"),
            Value::Float(f64::INFINITY),
            Value::Decimal("12.5".parse().unwrap()),
            Value::Bool(true),
            Value::Bytes([0, 255][..].into()),
            Value::Date(19782),
            Value::Timestamp(Timestamp {
                secs: 86_400,
                nanos: 500_000_000,
            }),
            Value::List(vec![text("a\"b"), text("é")]),
            Value::List(vec![Value::Object(std::sync::Arc::new(
                nql::types::value::Object::from_pairs([("n", Value::Int(1))])
            ))]),
        ]
    );

    let error = write(&path, "create", &ty, rows.clone()).unwrap_err();
    assert!(error.0.contains("already exists"), "{error}");
    write(&path, "append", &ty, rows.clone()).unwrap();
    assert_eq!(read_out(&path).len(), 4);

    // An error value ends the write and leaves the table as it was.
    let bad = vec![row(3, Value::Null), row(4, Value::Error("boom".into()))];
    let error = write(&path, "replace", &ty, bad).unwrap_err();
    assert!(error.0.contains("row 2, column 'name': boom"), "{error}");
    assert_eq!(read_out(&path).len(), 4);

    write(&path, "replace", &ty, rows[..1].to_vec()).unwrap();
    assert_eq!(read_out(&path).len(), 1);
    let _ = std::fs::remove_file(&path);
}

#[test]
fn a_failed_write_leaves_no_file() {
    let path = path("abort");
    let ty = list(standard("decimal"));
    let long = Value::Decimal("12345678901234567890.5".parse().unwrap());
    let error = write(&path, "create", &ty, vec![long]).unwrap_err();
    assert!(error.0.contains("exactly"), "{error}");
    assert!(!path.exists());
}
