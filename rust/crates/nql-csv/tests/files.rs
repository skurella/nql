//! A directory or a glob of files read as one list, and gzipped files.

use std::path::PathBuf;

use nql::package::prelude::*;
use nql::package::testing::read;
use nql::types::syntax::type_syntax;
use nql_csv::package;

fn dir(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("nql-csv-files-{name}-{}", std::process::id()));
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

fn row(a: i64, b: Value) -> Value {
    Value::Struct(vec![Value::Int(a), b])
}

#[test]
fn files_are_one_list_typed_over_all_of_them() {
    let text = |t: &str| Value::Text(t.into());
    let sales = dir(
        "one",
        &[
            ("b.csv", "a,b\n2,\n3,x\n"),
            ("a.csv", "a,b\n1,7\n"),
            ("c.tsv", "a\tb\n4\ty\n"),
            ("d.csv", "a,b\n"),
        ],
    );
    let all = sales.to_str().unwrap();
    let (ty, rows) = open(all, Options::new()).unwrap();
    assert_eq!(ty, "list(struct{a: int, b: text?})");
    assert_eq!(
        rows,
        [
            row(1, text("7")),
            row(2, Value::Null),
            row(3, text("x")),
            row(4, text("y"))
        ]
    );
    let (_, rows) = open(&format!("{all}/[ab].csv"), Options::new()).unwrap();
    assert_eq!(rows.len(), 3);
}

#[test]
fn a_different_header_is_named() {
    let failure = |name: &str, second: &str, options: Options| {
        let files = dir(name, &[("a.csv", "a,b\n1,2\n"), ("b.csv", second)]);
        let all = files.to_str().unwrap();
        let message = open(all, options).unwrap_err().0;
        message.replace(&format!("{all}/"), "")
    };
    for (second, expected) in [
        ("a,c\n", "b.csv: column 2 is 'c', but 'b' in a.csv"),
        ("b,a\n", "b.csv: column 1 is 'b', but 'a' in a.csv"),
        ("a\n", "b.csv: column 'b' is missing, which is in a.csv"),
        ("a,b,c\n", "b.csv: column 'c' is not in a.csv"),
        ("", "b.csv: is empty"),
        ("a,b\n1\n", "b.csv:2: 1 fields where 2 are expected"),
    ] {
        assert_eq!(failure("header", second, Options::new()), expected);
    }
    let bare = || Options::new().with("header", false);
    let message = failure("bare", "1,2,3\n", bare());
    assert_eq!(message, "b.csv: 3 columns, but 2 in a.csv");
    let files = dir("empty", &[("a.csv", ""), ("b.csv", "1\n"), ("c.csv", "")]);
    let (_, rows) = open(files.to_str().unwrap(), bare()).unwrap();
    assert_eq!(rows.len(), 1);
    let none = format!("{}/*.csv", dir("nothing", &[]).display());
    let message = open(&none, Options::new()).unwrap_err().0.to_string();
    assert_eq!(message, format!("{none}: no file matches"));
}

#[test]
fn gzip_by_name_out_and_by_its_bytes_in() {
    let ty = list(NqlType::structure(
        vec![field("a", primitive(&PrimitiveType::new("int")))],
        false,
    ));
    let rows: Vec<Value> = (0..10_000)
        .map(|n| Value::Struct(vec![Value::Int(n)]))
        .collect();
    let out = dir("gzip", &[]);
    for name in ["a.csv.gz", "b.tsv.gz"] {
        let path = out.join(name);
        let mut writer = package()
            .create(Options::at(path.to_str().unwrap()))
            .unwrap();
        writer.begin(&ty).unwrap();
        writer.write(rows.clone()).unwrap();
        writer.finish().unwrap();
        assert_eq!(std::fs::read(&path).unwrap()[..2], [0x1f, 0x8b]);
        let status = std::process::Command::new("gzip")
            .arg("-t")
            .arg(&path)
            .status();
        assert!(status.unwrap().success());
    }
    let (_, read_rows) = open(out.to_str().unwrap(), Options::new()).unwrap();
    assert_eq!(read_rows.len(), 20_000);
}
