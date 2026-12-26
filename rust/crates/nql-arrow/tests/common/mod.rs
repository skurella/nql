//! What the tests share: the JSON form that `tests/canonical.py` gives Arrow
//! values, and opening, reading and writing.

#![allow(dead_code)]

use std::path::{Path, PathBuf};

use nql::package::prelude::*;
use nql::package::testing::read;
use nql::package::Run;
use serde_json::{json, Map, Value as Json};

pub fn fixture(name: &str) -> String {
    format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))
}

/// A directory of this test's own, empty.
pub fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a directory");
    dir
}

pub fn package_of(path: &str) -> Box<dyn Package> {
    if path.ends_with(".arrow") || path.ends_with(".feather") {
        Box::new(nql_arrow::package())
    } else {
        Box::new(nql_arrow::parquet())
    }
}

pub fn open(path: &str) -> Source {
    package_of(path)
        .open(Options::at(path), &Context::none())
        .unwrap_or_else(|e| panic!("{e}"))
}

/// The type of a source's rows.
pub fn row_type(source: &Source) -> NqlType {
    match &source.ty.kind {
        Kind::List(list) => (*list.item).clone(),
        _ => panic!("not a list"),
    }
}

/// Every row, checked against the source's type.
pub fn rows(path: &str) -> (NqlType, Vec<Value>) {
    let source = open(path);
    let rows = read(&source).unwrap_or_else(|e| panic!("{e}"));
    (row_type(&source), rows)
}

pub fn request(source: &Source, request: &Request) -> Vec<Value> {
    let batches = source.reader.read(&[Vec::new()], request, &Run::new());
    batches
        .and_then(|b| b.collect_rows())
        .unwrap_or_else(|e| panic!("{e}"))
}

pub fn write(path: &str, options: Options, ty: &NqlType, batches: Vec<Vec<Value>>) {
    let mut writer = package_of(path).create(options).expect("a writer");
    writer
        .begin(&nql::package::list(ty.clone()))
        .unwrap_or_else(|e| panic!("{e}"));
    for batch in batches {
        writer.write(batch).unwrap_or_else(|e| panic!("{e}"));
    }
    writer.finish().unwrap_or_else(|e| panic!("{e}"));
}

pub fn canonical(ty: &NqlType, value: &Value) -> Json {
    match (&ty.kind, value) {
        (_, Value::Null) => Json::Null,
        (_, Value::Error(_)) => json!({"error": true}),
        (Kind::List(list), Value::List(items)) => {
            items.iter().map(|i| canonical(&list.item, i)).collect()
        }
        (Kind::Struct(record), Value::Struct(values)) => Json::Object(
            record
                .fields
                .iter()
                .zip(values)
                .map(|(f, v)| (f.name.clone(), canonical(&f.ty, v)))
                .collect(),
        ),
        (_, value) => free(value),
    }
}

/// A value that needs no type.
fn free(value: &Value) -> Json {
    match value {
        Value::Null => Json::Null,
        Value::Bool(b) => json!(b),
        Value::Int(n) => json!(n),
        Value::Float(x) if x.is_nan() => json!("nan"),
        Value::Float(x) if x.is_infinite() => json!(if *x > 0.0 { "inf" } else { "-inf" }),
        Value::Float(x) => json!(x),
        // A whole `uint64` is a number; other decimals are text.
        Value::Decimal(d) => json!(d.normalized().to_string()),
        Value::Text(t) => json!(&**t),
        Value::Bytes(b) => {
            let hex: String = b.iter().map(|b| format!("{b:02x}")).collect();
            json!({ "hex": hex })
        }
        Value::Date(d) => json!(d),
        Value::Timestamp(t) => json!([t.secs, t.nanos]),
        Value::List(items) => items.iter().map(free).collect(),
        Value::Object(object) => Json::Object(
            object
                .iter()
                .map(|(k, v)| (k.to_string(), free(v)))
                .collect::<Map<_, _>>(),
        ),
        other => panic!("{other:?} has no canonical form"),
    }
}

/// Numbers that pyarrow gives for `uint64` are text here: make them alike, and
/// compare floats by value.
pub fn alike(ours: &Json, theirs: &Json, at: &str) {
    match (ours, theirs) {
        (Json::Object(a), Json::Object(b)) => {
            let keys = |m: &Map<String, Json>| m.keys().cloned().collect::<Vec<_>>();
            assert_eq!(keys(a), keys(b), "{at}");
            for (key, value) in a {
                alike(value, &b[key], &format!("{at}.{key}"));
            }
        }
        (Json::Array(a), Json::Array(b)) => {
            assert_eq!(a.len(), b.len(), "{at}: {ours} and {theirs}");
            for (i, (a, b)) in a.iter().zip(b).enumerate() {
                alike(a, b, &format!("{at}[{i}]"));
            }
        }
        (Json::String(a), Json::Number(b)) | (Json::Number(b), Json::String(a)) => {
            assert_eq!(a, &b.to_string(), "{at}");
        }
        (Json::Number(a), Json::Number(b)) if a.is_f64() || b.is_f64() => {
            assert_eq!(a.as_f64(), b.as_f64(), "{at}");
        }
        _ => assert_eq!(ours, theirs, "{at}"),
    }
}

/// Rows against the JSON file pyarrow's reading gave.
pub fn alike_rows(ty: &NqlType, rows: &[Value], expected: &str) {
    let text = std::fs::read_to_string(expected).expect(expected);
    let theirs: Vec<Json> = serde_json::from_str(&text).expect("JSON");
    assert_eq!(rows.len(), theirs.len(), "{expected}");
    for (i, (row, theirs)) in rows.iter().zip(&theirs).enumerate() {
        alike(&canonical(ty, row), theirs, &format!("row {i}"));
    }
}
