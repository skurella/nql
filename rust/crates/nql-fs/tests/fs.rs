//! The package against a real directory.

use std::fs;
use std::path::{Path, PathBuf};

use nql::package::prelude::*;
use nql::package::testing::{follow, follow_with, read};
use nql::package::Limit;
use nql::session::Session;

/// A directory with an empty file, an empty directory, a file that is not text
/// and two files of one name.
fn tree(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("nql-fs-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    for directory in ["docs", "empty", "src/nested"] {
        fs::create_dir_all(root.join(directory)).unwrap();
    }
    fs::write(root.join("README.md"), "# Title\n\nSome words.\n").unwrap();
    fs::write(root.join("docs/README.md"), "docs\n").unwrap();
    fs::write(root.join("src/nested/a.rs"), "").unwrap();
    fs::write(root.join("src/blob"), [0xff, 0x00]).unwrap();
    root
}

fn open(root: &Path) -> Source {
    let options = Options::at(root.to_str().unwrap());
    nql_fs::package().open(options, &Context::none()).unwrap()
}

fn names(rows: &[Value]) -> Vec<String> {
    rows.iter()
        .map(|row| match row {
            Value::Struct(values) => match &values[0] {
                Value::Text(name) => name.to_string(),
                other => panic!("{other:?}"),
            },
            other => panic!("{other:?}"),
        })
        .collect()
}

#[test]
fn every_row_has_its_type_and_entries_are_sorted() {
    let root = tree("rows");
    let source = open(&root);
    let rows = read(&source).unwrap();
    let entries = follow(&source.ty, &rows, "entries").unwrap();
    assert_eq!(names(&entries[0]), ["README.md", "docs", "empty", "src"]);
    // A directory with nothing in it, and a file, have no entries.
    let inner = follow(&source.ty, &entries[0], "entries").unwrap();
    let counts: Vec<usize> = inner.iter().map(Vec::len).collect();
    assert_eq!(counts, [0, 1, 0, 2]);
    let text = follow(&source.ty, &inner[3], "text").unwrap();
    assert_eq!(
        text,
        [vec![], vec![]],
        "a blob and a directory have no text"
    );
    let lines = follow(&source.ty, &entries[0], "lines").unwrap();
    assert_eq!(lines[0].len(), 3);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_limit_and_the_fields_used() {
    let root = tree("push");
    let source = open(&root);
    let rows = read(&source).unwrap();
    let request = Request {
        limit: Some(Limit {
            skip: 1,
            take: Some(2),
        }),
        fields: Some(vec!["name".into(), "path".into()]),
        ..Request::default()
    };
    let entries = follow_with(&source.ty, &rows, "entries", &request).unwrap();
    assert_eq!(names(&entries[0]), ["docs", "empty"]);
    let Value::Struct(first) = &entries[0][0] else {
        panic!("not a struct");
    };
    assert_eq!(first[2], Value::Null, "size is not used, so not read");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_session_queries_it() {
    let root = tree("session");
    let mut session = Session::new().with(nql_fs::package());
    let location = format!("fs:{}", root.display());
    session
        .open_location(None, &location, Options::new())
        .unwrap();
    let run = |query: &str| session.prepare(query).unwrap().run().unwrap();
    // Two files have one name: a walk keeps both.
    let all = run("count(recurse(entries, f => f.entries))");
    assert_eq!(all, Value::Int(8));
    let names = run(r#"recurse(entries, f => f.entries)[name = "README.md"].name"#);
    assert_eq!(names, Value::List(vec![Value::Text("README.md".into()); 2]));
    assert!(session.prepare(r#"entries[kind = "folder"]"#).is_err());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn glob_matches_paths_in_a_query() {
    let root = tree("glob");
    let mut session = Session::new().with(nql_fs::package());
    let location = format!("fs:{}", root.display());
    session
        .open_location(None, &location, Options::new())
        .unwrap();
    for (pattern, expected) in [
        ("*.md", &["README.md"][..]),
        ("R?ADME.*", &["README.md"]),
        ("s*", &["src"]),
        ("*.rs", &[]),
        ("**", &["README.md", "docs", "empty", "src"]),
    ] {
        let query = format!("entries[glob(path, \"{pattern}\")].name");
        let found = session.prepare(&query).unwrap().run().unwrap();
        let expected = expected.iter().map(|n| Value::Text((*n).into())).collect();
        assert_eq!(found, Value::List(expected), "{pattern}");
    }
    for (query, expected) in [
        (r#"glob("src/nested/a.rs", "*.rs")"#, true),
        (r#"glob("src/nested/a.rs", "src/*.rs")"#, false),
        (r#"glob("src/nested/a.rs", "src/**.rs")"#, true),
        (r#"glob("src/a.rs", "src/*.r?")"#, true),
    ] {
        let found = session.prepare(query).unwrap().run().unwrap();
        assert_eq!(found, Value::Bool(expected), "{query}");
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_function_of_a_taken_name_is_refused() {
    let session = Session::new().with(nql_fs::package());
    let error = session.try_with(nql_fs::package()).err().unwrap();
    assert_eq!(
        error.message,
        "package 'fs' adds the function 'glob', which there is already"
    );
}
