use std::fs::{self, OpenOptions};
use std::io::Write;
use std::time::{Duration, Instant};

use nql::package::prelude::*;

/// The rows until caught up and `count` of them, and where to go on from.
fn rows(commits: &mut dyn Commits, count: usize) -> (Vec<Value>, Value) {
    let started = Instant::now();
    let mut rows = Vec::new();
    loop {
        let commit = commits.next(Duration::from_millis(20)).unwrap();
        for (_, change) in commit.changes {
            let TableChange::Append { rows: new, .. } = change else {
                panic!("{change:?}");
            };
            rows.extend(new.into_iter().map(|(_, row)| row));
        }
        if commit.caught_up && rows.len() >= count {
            return (rows, commit.position.unwrap());
        }
        assert!(started.elapsed() < Duration::from_secs(30), "{rows:?}");
    }
}

/// Quoted fields over several lines, a quote within a field, and a record that
/// comes in pieces.
#[test]
fn records_are_followed_and_gone_on_from() {
    let path = std::env::temp_dir().join(format!("nq-follow-{}.csv", std::process::id()));
    fs::write(
        &path,
        "\u{feff}id,note\n1,\"two\nlines, \"\"said\"\"\"\n2,5\" pipe\n",
    )
    .unwrap();
    let append = |text: &str| {
        let file = OpenOptions::new().append(true).open(&path);
        file.unwrap().write_all(text.as_bytes()).unwrap();
    };
    let source = nql_csv::package()
        .open(Options::at(path.to_str().unwrap()), &Context::none())
        .unwrap();
    let feed = source.reader.feed().unwrap();
    let wanted = [Wanted {
        table: feed.table.clone(),
        fields: None,
    }];
    let mut commits = feed.log.open(&wanted, None, &Run::new()).unwrap();
    let row = |id: i64, note: &str| Value::Struct(vec![Value::Int(id), Value::Text(note.into())]);
    let (first, at) = rows(&mut *commits, 2);
    assert_eq!(first, [row(1, "two\nlines, \"said\""), row(2, "5\" pipe")]);
    let whole = nql::package::testing::read(&source).unwrap();
    assert_eq!(first, whole);

    append("3,\"not");
    append(" yet\n");
    assert!(rows(&mut *commits, 0).0.is_empty());
    append("over\"\n4,x\n");
    let both = [row(3, "not yet\nover"), row(4, "x")];
    assert_eq!(rows(&mut *commits, 2).0, both);
    let mut resumed = feed.log.open(&wanted, Some(&at), &Run::new()).unwrap();
    assert_eq!(rows(&mut *resumed, 2).0, both);
    fs::remove_file(path).unwrap();
}
