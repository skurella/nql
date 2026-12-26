//! Following a file of lines, and keeping a JSON file written.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use nql::change::{diff, Held};
use nql::package::prelude::*;
use nql::package::Rewritten;

const SOON: Duration = Duration::from_millis(30);

fn file(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("nql-json-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("rows.ndjson");
    let _ = std::fs::remove_file(&path);
    path
}

fn append(path: &Path, text: &str) {
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .unwrap();
    file.write_all(text.as_bytes()).unwrap();
}

fn open(path: &Path, ty: Option<&str>) -> Source {
    let named = |_: &str| {
        let id = field("id", primitive(&PrimitiveType::new("int")));
        Ok(NqlType::structure(vec![id], false))
    };
    let mut options = Options::at(path.to_str().unwrap());
    if let Some(ty) = ty {
        options = options.with("type", ty);
    }
    let context = Context::new(&named);
    nql_json::package().open(options, &context).unwrap()
}

fn follow(source: &Source, from: Option<&Value>) -> nql::package::Result<Box<dyn Commits>> {
    let feed = source.reader.feed().expect("a file of lines has a feed");
    assert!(feed.grows);
    assert_eq!(feed.names, Names::Given);
    let wanted = Wanted {
        table: feed.table.clone(),
        fields: None,
    };
    feed.log.open(&[wanted], from, &Run::new())
}

/// The next commit's rows as (offset, id field) and its position.
fn next(commits: &mut dyn Commits) -> (Vec<(i64, String)>, Value) {
    let commit = commits.next(SOON).unwrap();
    assert!(commit.caught_up);
    let mut rows = Vec::new();
    for (table, change) in commit.changes {
        assert_eq!(table, 0);
        let TableChange::Append { part: 0, rows: new } = change else {
            panic!("{change:?}");
        };
        for (id, row) in new {
            let [Value::Int(offset)] = id.decode()[..] else {
                panic!("{id}");
            };
            let row = match row {
                Value::Struct(fields) => format!("{:?}", fields[0]),
                Value::Object(object) => format!("{:?}", object.get("id").unwrap()),
                other => format!("{other:?}"),
            };
            rows.push((offset, row));
        }
    }
    (rows, commit.position.expect("a file goes on from anywhere"))
}

/// The byte a position is at.
fn byte(position: &Value) -> i64 {
    let Value::Object(object) = position else {
        panic!("{position:?}");
    };
    let Some(&Value::Int(byte)) = object.get("byte") else {
        panic!("{position:?}");
    };
    byte
}

fn ids(rows: &[(i64, &str)]) -> Vec<(i64, String)> {
    rows.iter().map(|&(at, id)| (at, id.to_string())).collect()
}

#[test]
fn lines_come_as_they_are_appended() {
    for ty in [None, Some("row")] {
        let path = file(&format!("follow-{}", ty.is_some()));
        append(&path, "{\"id\":1}\n\n{\"id\":2}\n{\"id\"");
        let source = open(&path, ty);
        let mut commits = follow(&source, None).unwrap();
        let (rows, position) = next(&mut *commits);
        assert_eq!(rows, ids(&[(0, "Int(1)"), (10, "Int(2)")]));
        assert_eq!(byte(&position), 19);
        let torn = position.clone();

        // A torn line waits, and is whole later.
        assert_eq!(next(&mut *commits), (Vec::new(), position));
        append(&path, ":3}\r\n{\"id\":4}\n");
        let (rows, position) = next(&mut *commits);
        assert_eq!(rows, ids(&[(19, "Int(3)"), (29, "Int(4)")]));
        assert_eq!(byte(&position), 38);

        // Going on from a position.
        let mut resumed = follow(&source, Some(&torn)).unwrap();
        assert_eq!(next(&mut *resumed), (rows, position));
    }
}

/// Rotated by copying and truncating: the file is shorter for a moment, and
/// longer again when it is looked at.
#[test]
fn a_file_truncated_and_grown_again_is_an_error() {
    let path = file("regrown");
    append(&path, "{\"id\":1}\n{\"id\":2}\n");
    let source = open(&path, None);
    let mut commits = follow(&source, None).unwrap();
    let (_, position) = next(&mut *commits);
    std::fs::write(&path, "").unwrap();
    append(&path, "{\"id\":3}\n{\"id\":4}\n{\"id\":5}\n");
    let error = commits.next(SOON).unwrap_err();
    assert!(error.0.contains("written again"), "{error}");
    let error = follow(&source, Some(&position)).err().unwrap();
    assert!(error.0.contains("truncated or replaced"), "{error}");

    // A copy, as one brought back from elsewhere, goes on.
    let mut commits = follow(&source, None).unwrap();
    let (_, position) = next(&mut *commits);
    let other = path.with_extension("new");
    std::fs::copy(&path, &other).unwrap();
    std::fs::rename(&other, &path).unwrap();
    append(&path, "{\"id\":6}\n");
    let mut resumed = follow(&source, Some(&position)).unwrap();
    assert_eq!(next(&mut *resumed).0, ids(&[(27, "Int(6)")]));
}

#[test]
fn a_file_that_shrinks_or_is_replaced_is_an_error() {
    let path = file("shrinks");
    append(&path, "{\"id\":1}\n{\"id\":2}\n");
    let source = open(&path, None);
    let mut commits = follow(&source, None).unwrap();
    next(&mut *commits);
    std::fs::write(&path, "{\"id\":3}\n").unwrap();
    let error = commits.next(SOON).unwrap_err();
    assert!(error.0.contains("truncated"), "{error}");

    let mut commits = follow(&source, None).unwrap();
    next(&mut *commits);
    let other = path.with_extension("new");
    std::fs::write(&other, "{\"id\":3}\n{\"id\":4}\n").unwrap();
    std::fs::rename(&other, &path).unwrap();
    let error = commits.next(SOON).unwrap_err();
    assert!(error.0.contains("replaced"), "{error}");
}

#[test]
fn a_cancelled_wait_ends() {
    let path = file("cancelled");
    append(&path, "");
    let feed = open(&path, None).reader.feed().unwrap();
    let run = Run::new();
    let wanted = Wanted {
        table: feed.table.clone(),
        fields: None,
    };
    let mut commits = feed.log.open(&[wanted], None, &run).unwrap();
    let cancel = run.clone();
    let thread = std::thread::spawn(move || {
        std::thread::sleep(SOON);
        cancel.cancel();
    });
    let error = commits.next(Duration::from_secs(60)).unwrap_err();
    assert_eq!(error, PackageError::cancelled());
    thread.join().unwrap();
}

#[test]
fn a_stream_ends_with_its_last_line() {
    let input = std::io::Cursor::new(b"{\"id\":1}\n{\"id\":2}".to_vec());
    let source = nql_json::package()
        .open_stream(
            "a pipe",
            input,
            Options::new().with("lines", true),
            &Context::none(),
        )
        .unwrap();
    let mut commits = follow(&source, None).unwrap();
    let mut found = Vec::new();
    loop {
        let commit = commits.next(SOON).unwrap();
        for (_, change) in commit.changes {
            let TableChange::Append { rows, .. } = change else {
                panic!("{change:?}");
            };
            found.extend(rows.into_iter().map(|(id, _)| id.to_string()));
        }
        if commit.ended {
            break;
        }
    }
    assert_eq!(found, ["0", "9"]);
}

#[test]
fn a_json_file_is_written_whole_again() {
    let path = file("rewritten").with_extension("json");
    let row = NqlType::structure(
        vec![field("id", primitive(&PrimitiveType::new("int")))],
        false,
    );
    let ty = list(row);
    let value = |ids: &[i64]| {
        let rows = ids.iter().map(|&id| Value::Struct(vec![Value::Int(id)]));
        Held::new(Value::List(rows.collect()), &ty)
    };
    let target = path.to_str().unwrap().to_string();
    let create = move || {
        let options = Options::at(&target).with("compact", true);
        nql_json::package().create(options)
    };
    let mut replica = Rewritten::new(create, Duration::from_secs(3600));
    let shape = Shape {
        ty: ty.clone(),
        key: None,
        grows: false,
    };
    assert_eq!(replica.begin(&shape).unwrap(), None);
    assert!(!path.exists());
    let at = Value::Object(Default::default());
    replica.reset(&value(&[1]), &at).unwrap();
    let written = |path: &Path| std::fs::read_to_string(path).unwrap();
    assert_eq!(written(&path), "[{\"id\":1}]\n");

    // Held back until it is due, or the end.
    let change = diff(&value(&[1]), &value(&[1, 2]));
    replica.apply(change.as_ref(), &at).unwrap();
    replica.idle().unwrap();
    assert_eq!(written(&path), "[{\"id\":1}]\n");
    assert_eq!(replica.finish().unwrap().rows, 2);
    assert_eq!(written(&path), "[{\"id\":1},{\"id\":2}]\n");
}
