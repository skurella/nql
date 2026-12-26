//! Files written by pyarrow and duckdb (`tests/fixtures.py`).

mod common;

use common::*;
use nql::package::prelude::*;
use nql::package::Run;
use nql::types::syntax::type_syntax;

#[test]
fn files_read_as_pyarrow_reads_them() {
    for name in [
        "types.parquet",
        "types.feather",
        "stream.arrow",
        "snappy.parquet",
        "lz4.parquet",
        "gzip.parquet",
    ] {
        let (ty, rows) = rows(&fixture(name));
        alike_rows(&ty, &rows, &fixture(&format!("{name}.json")));
    }
}

#[test]
fn types_are_arrows() {
    let ty = row_type(&open(&fixture("types.feather")));
    let written = type_syntax(&ty);
    for expected in [
        "int8: arrow.int8?",
        "uint64: arrow.uint64?",
        "flag: bool?",
        "float16: arrow.float32?",
        "price: arrow.`decimal(10,2)`?",
        "decimal256: arrow.`decimal(60,4)`?",
        "negative_scale: arrow.`decimal(5,-2)`?",
        "large_text: arrow.utf8?",
        "fixed: arrow.`fixed_binary(4)`?",
        "date64: arrow.date?",
        "timestamp_s: arrow.`timestamp(s)`?",
        "timestamp_ns_utc: arrow.`timestamp(ns,UTC)`?",
        "time_ns: arrow.time?",
        "duration: arrow.duration?",
        "interval: arrow.interval?",
        "word: arrow.utf8?",
        "number: arrow.int64?",
        "nothing: dynamic?",
        "matrix: list(list(arrow.int64?)?)?",
        "map: list(struct{key: arrow.utf8, value: arrow.int64?})?",
        "required: struct{id: arrow.int32, name: arrow.utf8?}?",
    ] {
        assert!(written.contains(expected), "{expected} in {written}");
    }
    assert_eq!(ty.kind.as_struct().unwrap().name.as_deref(), Some("types"));
    // Decimals beyond 38 digits are errors in their place, the others are not.
    let (ty, rows) = rows(&fixture("types.feather"));
    let column = ty
        .kind
        .as_struct()
        .unwrap()
        .field_index("decimal256")
        .unwrap();
    let errors = rows
        .iter()
        .filter(|row| matches!(row, Value::Struct(v) if matches!(v[column], Value::Error(_))));
    assert!(errors.count() > 0);
}

#[test]
fn a_directory_and_a_glob_are_their_files() {
    let source = open(&fixture("parts"));
    let row = row_type(&source);
    // One file's `id` is nullable, so the column is.
    assert_eq!(
        type_syntax(&row),
        "struct{id: arrow.int64?, name: arrow.utf8?}"
    );
    assert_eq!(row.kind.as_struct().unwrap().name.as_deref(), Some("parts"));
    assert_eq!(rows(&fixture("parts")).1.len(), 7);
    assert_eq!(rows(&fixture("parts/part-[02].parquet")).1.len(), 7);
    assert_eq!(rows(&fixture("parts/*-2.parquet")).1.len(), 3);
}

#[test]
fn files_that_cannot_be_read_say_why() {
    let package = nql_arrow::parquet();
    let error = |path: &str| {
        package
            .open(Options::at(path), &Context::none())
            .unwrap_err()
            .0
    };
    assert!(error("/nowhere/a.parquet").contains("/nowhere/a.parquet"));
    assert!(error(&fixture("types.feather")).contains("types.feather"));
    assert!(error(&fixture("parts/*.csv")).contains("no file matches"));
    let dir = scratch("differing");
    std::fs::copy(fixture("parts/part-0.parquet"), dir.join("a.parquet")).unwrap();
    std::fs::copy(fixture("snappy.parquet"), dir.join("b.parquet")).unwrap();
    let message = error(dir.to_str().unwrap());
    assert!(
        message.contains("b.parquet: column 1 is 'int32', but 'id'"),
        "{message}"
    );
    let misspelled = Options::at("a.parquet").with("compresion", "zstd");
    assert!(package
        .open(misspelled, &Context::none())
        .unwrap_err()
        .0
        .contains("compresion"));
}

fn column(row: &Value, i: usize) -> &Value {
    match row {
        Value::Struct(values) => &values[i],
        other => panic!("{other:?}"),
    }
}

#[test]
fn columns_and_limits_are_pushed_down() {
    for name in ["types.parquet", "types.feather"] {
        let source = open(&fixture(name));
        let all = request(&source, &Request::default());
        for (skip, take) in [
            (0, Some(0)),
            (0, Some(3)),
            (5, Some(9)),
            (16, None),
            (40, Some(1)),
        ] {
            let limited = Request {
                limit: Some(Limit { skip, take }),
                fields: Some(vec!["text".into(), "int32".into()]),
                ..Request::default()
            };
            assert_eq!(source.reader.accept(&limited), Accept::Exactly);
            let got = request(&source, &limited);
            let skipped = all.iter().skip(skip as usize);
            let expected: Vec<&Value> = skipped
                .take(take.map_or(usize::MAX, |t| t as usize))
                .collect();
            assert_eq!(got.len(), expected.len(), "{name} {skip} {take:?}");
            let ty = row_type(&source);
            let record = ty.kind.as_struct().unwrap();
            for (got, expected) in got.iter().zip(expected) {
                for (i, field) in record.fields.iter().enumerate() {
                    if limited.uses(&field.name) {
                        let same = |v: &Value| canonical(&field.ty, v);
                        assert_eq!(same(column(got, i)), same(column(expected, i)));
                    } else {
                        assert_eq!(column(got, i), &Value::Null);
                    }
                }
            }
        }
        // No column at all still counts the rows.
        let none = Request {
            fields: Some(Vec::new()),
            ..Request::default()
        };
        assert_eq!(request(&source, &none).len(), all.len(), "{name}");
    }
}

#[test]
fn a_cancelled_read_stops() {
    let source = open(&fixture("types.parquet"));
    let run = Run::new();
    run.cancel();
    let batches = source.reader.read(&[Vec::new()], &Request::default(), &run);
    assert!(batches.unwrap().collect_rows().is_err());
}

#[test]
fn types_are_named_and_the_unsupported_are_errors() {
    use std::sync::Arc;

    use arrow_array::types::Int32Type;
    use arrow_array::{ArrayRef, RecordBatch, RunArray};

    let package = nql_arrow::package();
    let named = |text: &str| {
        package
            .type_named(text)
            .map(|t| t.qualified_name().to_string())
    };
    assert_eq!(named("decimal(10, 2)").unwrap(), "arrow.`decimal(10,2)`");
    assert_eq!(named("decimal(50,2)").unwrap(), "arrow.`decimal(50,2)`");
    assert_eq!(
        named("fixed_binary(16)").unwrap(),
        "arrow.`fixed_binary(16)`"
    );
    assert_eq!(
        named("timestamp(us, UTC)").unwrap(),
        "arrow.`timestamp(us,UTC)`"
    );
    assert_eq!(named("decimal(80,2)"), None);
    assert_eq!(named("int128"), None);
    for declared in package.types() {
        assert_eq!(named(declared.name()).unwrap(), declared.qualified_name());
    }
    let int32 = package.type_named("int32").unwrap();
    assert_eq!(int32.widest().qualified_name(), "arrow.int64");

    let runs: RunArray<Int32Type> = ["a", "a", "b"].into_iter().collect();
    let batch = RecordBatch::try_from_iter([("run", Arc::new(runs) as ArrayRef)]).unwrap();
    let ty = nql_arrow::type_of(&batch.schema());
    assert_eq!(type_syntax(&ty), "struct{run: arrow.unsupported}");
    let rows = nql_arrow::batch_to_rows(&batch);
    assert!(rows
        .iter()
        .all(|row| matches!(column(row, 0), Value::Error(_))));
}
