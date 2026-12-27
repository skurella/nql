//! A directory or a glob of files, read as one list.

use std::path::PathBuf;

use nql::package::prelude::*;
use nql::package::testing::read;
use nql::types::syntax::type_syntax;
use nql_json::package;

fn dir(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("nql-json-files-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for (name, content) in files {
        std::fs::write(dir.join(name), content).unwrap();
    }
    dir
}

fn open(location: &str, options: Options) -> nql::package::Result<(String, Vec<Value>)> {
    let source = package().open(options.with("location", location), &Context::none())?;
    let rows = read(&source)?;
    Ok((type_syntax(&source.ty), rows))
}

fn ints(rows: &[Value]) -> Vec<i64> {
    rows.iter()
        .map(|row| match row {
            Value::Int(n) => *n,
            other => panic!("{other:?}"),
        })
        .collect()
}

#[test]
fn lines_and_documents_are_one_list_in_name_order() {
    let logs = dir(
        "mixed",
        &[
            ("b.ndjson", "3\n4\n"),
            ("a.ndjson", "1\n2\n"),
            ("c.json", "[5,\n6]"),
            ("d.json", "[]"),
            ("e.json", "7"),
            ("f.ndjson", ""),
            (".hidden.ndjson", "0"),
            ("_skipped.ndjson", "0"),
            ("notes.txt", "0"),
        ],
    );
    let all = logs.to_str().unwrap();
    let (ty, rows) = open(all, Options::new()).unwrap();
    assert_eq!(ty, "list(dynamic)");
    // `_` hides a file from a directory, not from a glob.
    assert_eq!(ints(&rows), [1, 2, 3, 4, 5, 6, 7]);
    let (_, rows) = open(&format!("{all}/*.ndjson"), Options::new()).unwrap();
    assert_eq!(ints(&rows), [0, 1, 2, 3, 4]);
    // One match is a list too, as is a document that is one value.
    let (ty, rows) = open(&format!("{all}/e*.json"), Options::new()).unwrap();
    assert_eq!((ty.as_str(), ints(&rows)), ("list(dynamic)", vec![7]));
}

#[test]
fn a_type_is_inferred_over_every_file() {
    let logs = dir(
        "infer",
        &[
            ("1.ndjson", "{\"a\":1}\n"),
            ("2.json", "[{\"a\":2.5,\"b\":\"x\"}]"),
        ],
    );
    let all = logs.to_str().unwrap();
    let (ty, _) = open(all, Options::new().with("infer", true)).unwrap();
    assert_eq!(ty, "list(struct{a: float, b: text?})");
    let (ty, rows) = open(all, Options::new().with("infer", 1)).unwrap();
    assert_eq!(ty, "list(struct{a: int})");
    assert!(matches!(&rows[1], Value::Struct(v) if matches!(v[0], Value::Error(_))));
    // A null in any document makes the elements optional.
    std::fs::write(logs.join("3.json"), "[null]").unwrap();
    assert_eq!(open(all, Options::new()).unwrap().0, "list(dynamic?)");
}

#[test]
fn errors_name_the_file() {
    let logs = dir("broken", &[("a.ndjson", "1\n"), ("b.ndjson", "2\n{\n")]);
    let all = format!("{}/*.ndjson", logs.display());
    let message = open(&all, Options::new()).unwrap_err().0.to_string();
    assert!(message.contains("b.ndjson:2:2: "), "{message}");
    let none = format!("{}/*.json", logs.display());
    let message = open(&none, Options::new()).unwrap_err().0.to_string();
    assert_eq!(message, format!("{none}: no file matches"));
    let empty = dir("none", &[]);
    let message = open(empty.to_str().unwrap(), Options::new())
        .unwrap_err()
        .0
        .to_string();
    assert!(message.ends_with(": no JSON files"), "{message}");
    let message = open(&all, Options::new().with("follow", true))
        .unwrap_err()
        .0
        .to_string();
    assert_eq!(message, "options: 'follow' reads one file");
}

#[test]
fn a_file_of_that_very_name_wins_over_the_glob() {
    let logs = dir("literal", &[("a[1].ndjson", "1"), ("a1.ndjson", "2")]);
    let named = format!("{}/a[1].ndjson", logs.display());
    assert_eq!(ints(&open(&named, Options::new()).unwrap().1), [1]);
    let glob = format!("{}/a[0-9].ndjson", logs.display());
    assert_eq!(ints(&open(&glob, Options::new()).unwrap().1), [2]);
}

/// Each file is read when the one before is done.
#[test]
fn files_are_read_one_after_the_other() {
    let logs = dir("stream", &[("a.ndjson", "1\n"), ("b.ndjson", "2\n")]);
    let source = package()
        .open(Options::at(logs.to_str().unwrap()), &Context::none())
        .unwrap();
    let mut batches = source
        .reader
        .read(&[Vec::new()], &Default::default(), &Run::new())
        .unwrap();
    std::fs::write(logs.join("b.ndjson"), "3\n").unwrap();
    let rows: Vec<Value> = batches.next().unwrap().unwrap().into_rows();
    assert_eq!(ints(&rows), [1, 3]);
}
