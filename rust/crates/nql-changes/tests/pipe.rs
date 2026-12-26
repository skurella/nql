//! A log applied in another process gives the same value: this test runs itself
//! again, to read a pipe.

use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::time::Duration;

use nql::change::random::{self, Rng};
use nql::change::{apply, Change, Held};
use nql::package::prelude::*;

const CHILD: &str = "NQL_CHANGES_READS_A_PIPE";

fn named(name: &str) -> nql::package::Result<NqlType> {
    Ok(primitive(&PrimitiveType::new(name)))
}

/// Follows the log on standard input to its end, and writes its value to the
/// file named.
fn child(out: &str) {
    let package = nql_changes::package();
    let source = package
        .open(Options::at("changes:-"), &Context::new(&named))
        .unwrap();
    let feed = source.reader.feed().unwrap();
    let wanted = Wanted {
        table: feed.table.clone(),
        fields: None,
    };
    let mut commits = feed.log.open(&[wanted], None, &Run::new()).unwrap();
    let mut value: Option<Held> = None;
    loop {
        let commit = commits.next(Duration::from_millis(100)).unwrap();
        for (_, change) in commit.changes {
            let TableChange::Change(change) = change else {
                panic!("{change:?}");
            };
            value = Some(match change {
                Change::Set(new) => new,
                change => apply(&value.expect("a value first"), &change).unwrap(),
            });
        }
        if commit.ended {
            break;
        }
    }
    let mut writer = package.create(Options::at(out)).unwrap();
    writer.begin(&source.ty).unwrap();
    let rows = match value.expect("a value").to_value() {
        Value::List(rows) => rows,
        one => vec![one],
    };
    writer.write(rows).unwrap();
    writer.finish().unwrap();
}

/// What a log written by a plain writer holds: its lines but the header, which
/// names the stream.
fn body(path: &std::path::Path) -> String {
    let text = std::fs::read_to_string(path).unwrap();
    text.split_once('\n').unwrap().1.to_string()
}

#[test]
fn another_process_holds_the_same_value() {
    if let Ok(out) = std::env::var(CHILD) {
        return child(&out);
    }
    let package = nql_changes::package();
    let dir = std::env::temp_dir().join(format!("nql-changes-pipe-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (seed, compress) in [(1, false), (2, true), (7, false), (11, true), (23, false)] {
        // A log of random changes to a random value.
        let mut rng = Rng::new(seed);
        let shape = random::shape(&mut rng, 3);
        let ty = shape.ty();
        let path = dir.join("log.changes");
        let _ = std::fs::remove_file(&path);
        let options = Options::at(path.to_str().unwrap()).with("compress", compress);
        let mut replica = package.keep(options).unwrap();
        let kept = Shape {
            ty: ty.clone(),
            key: None,
            grows: false,
        };
        replica.begin(&kept).unwrap();
        let mut value = random::held(&mut rng, &shape);
        let none = Value::Object(Default::default());
        replica.reset(&value, &none).unwrap();
        for _ in 0..30 {
            let change = random::change(&mut rng, &value, &shape);
            replica.apply(change.as_ref(), &none).unwrap();
            if let Some(change) = change {
                value = apply(&value, &change).unwrap();
            }
        }
        replica.finish().unwrap();

        // Fed to the child a few bytes at a time.
        let out = dir.join("out.changes");
        let mut process = Command::new(std::env::current_exe().unwrap())
            .args(["another_process_holds_the_same_value", "--exact"])
            .env(CHILD, &out)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut input = process.stdin.take().unwrap();
        for piece in std::fs::read(&path).unwrap().chunks(701) {
            input.write_all(piece).unwrap();
            input.flush().unwrap();
        }
        drop(input);
        let mut said = String::new();
        process
            .stdout
            .take()
            .unwrap()
            .read_to_string(&mut said)
            .unwrap();
        assert!(process.wait().unwrap().success(), "seed {seed}: {said}");

        let expected = dir.join("expected.changes");
        let mut writer = package
            .create(Options::at(expected.to_str().unwrap()))
            .unwrap();
        writer.begin(&ty).unwrap();
        let rows = match value.to_value() {
            Value::List(rows) => rows,
            one => vec![one],
        };
        writer.write(rows).unwrap();
        writer.finish().unwrap();
        assert_eq!(body(&out), body(&expected), "seed {seed}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}
