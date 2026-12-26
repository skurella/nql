//! Writers that are killed, start again or meet, and what a follower then reads.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use nql::change::{apply, diff, Change, Held, Key, Rows};
use nql::package::prelude::*;
use nql::package::testing::read;
use nql::types::time::Timestamp;
use nql::types::value::Object;

use super::{directory, object};
use crate::package;

fn int() -> NqlType {
    primitive(&PrimitiveType::new("int"))
}

fn ints(items: &[i64]) -> Held {
    Held::List(Rows::from_keyed(items.iter().map(|n| {
        let key = Key::of_value(&Value::Int(*n));
        (key.clone(), key, Held::Value(Value::Int(*n)))
    })))
}

fn at(n: i64) -> Value {
    object(&[("db", Value::Int(n))])
}

fn options(path: &Path) -> Options {
    Options::at(path.to_str().unwrap())
}

fn writer(path: &Path, ty: NqlType) -> Box<dyn Replica> {
    let mut replica = package().keep(options(path)).unwrap();
    let shape = Shape {
        ty,
        key: None,
        grows: false,
    };
    replica.begin(&shape).unwrap();
    replica
}

fn open(path: &Path, raw: bool) -> Source {
    let named = |name: &str| Ok(primitive(&PrimitiveType::new(name)));
    let options = options(path).with("raw", raw);
    package().open(options, &Context::new(&named)).unwrap()
}

/// A follower, and the value what it has read gives.
struct Follower {
    commits: Box<dyn Commits>,
    value: Option<Held>,
    position: Option<Value>,
}

impl Follower {
    fn new(path: &Path, from: Option<&Value>) -> Follower {
        let feed = open(path, false).reader.feed().unwrap();
        let wanted = Wanted {
            table: feed.table.clone(),
            fields: None,
        };
        Follower {
            commits: feed.log.open(&[wanted], from, &Run::new()).unwrap(),
            value: None,
            position: None,
        }
    }

    fn take(&mut self) -> nql::package::Result<Option<Held>> {
        for _ in 0..8 {
            let commit = self.commits.next(Duration::from_millis(2))?;
            self.position = commit.position.or(self.position.take());
            for (_, change) in commit.changes {
                let TableChange::Change(change) = change else {
                    panic!("{change:?}");
                };
                self.value = Some(match change {
                    Change::Set(value) => value,
                    change => apply(self.value.as_ref().unwrap(), &change).unwrap(),
                });
            }
        }
        Ok(self.value.clone())
    }
}

#[test]
fn a_follower_reads_across_a_writer_killed_in_a_large_value() {
    let path = directory("killed-parts").join("x.changes");
    let mut replica = writer(&path, list(int()));
    replica.reset(&ints(&[1]), &at(0)).unwrap();
    let whole = std::fs::read(&path).unwrap();
    let old: Vec<i64> = (0..2500).collect();
    replica.reset(&ints(&old), &at(1)).unwrap();
    replica.finish().unwrap();
    // Killed after the first part of message 1.
    let all = std::fs::read(&path).unwrap();
    let part = all[whole.len()..].iter().position(|b| *b == b'\n').unwrap() + 1;
    std::fs::write(&path, &all[..whole.len() + part]).unwrap();
    let mut follower = Follower::new(&path, None);
    follower.take().unwrap();

    let new: Vec<i64> = (5000..7500).collect();
    let mut replica = writer(&path, list(int()));
    replica.reset(&ints(&new), &at(2)).unwrap();
    replica.finish().unwrap();
    assert_eq!(follower.take().unwrap(), Some(ints(&new)));
}

#[test]
fn a_follower_reads_across_a_line_torn_anywhere() {
    let path = directory("killed-line").join("x.changes");
    for keep in 0..90 {
        let _ = std::fs::remove_file(&path);
        let mut replica = writer(&path, list(int()));
        replica.reset(&ints(&[1]), &at(0)).unwrap();
        let whole = std::fs::read(&path).unwrap();
        let change = diff(&ints(&[1]), &ints(&[1, 1000, 2000]));
        replica.apply(change.as_ref(), &at(1)).unwrap();
        replica.finish().unwrap();
        let all = std::fs::read(&path).unwrap();
        if whole.len() + keep >= all.len() {
            break;
        }
        std::fs::write(&path, &all[..whole.len() + keep]).unwrap();
        let mut follower = Follower::new(&path, None);
        follower.take().unwrap();

        let mut replica = writer(&path, list(int()));
        let change = diff(&ints(&[1]), &ints(&[1, 3000, 4000]));
        replica.apply(change.as_ref(), &at(1)).unwrap();
        replica.finish().unwrap();
        let expected = ints(&[1, 3000, 4000]);
        assert_eq!(follower.take().unwrap(), Some(expected.clone()), "{keep}");
        // And one that reads it all afterwards, or goes on from the middle.
        assert_eq!(Follower::new(&path, None).take().unwrap(), Some(expected));
        let mut resumed = Follower::new(&path, follower.position.as_ref());
        assert_eq!(resumed.take().unwrap(), None);
    }
}

#[test]
fn a_log_is_only_appended_to() {
    for name in ["x.changes", "x.changes.zst"] {
        let path = directory("appended").join(name);
        let mut replica = writer(&path, list(int()));
        replica.reset(&ints(&[1]), &at(0)).unwrap();
        let mut follower = Follower::new(&path, None);
        follower.take().unwrap();
        // Killed between two messages: a zstd frame is left open.
        drop(replica);
        let before = std::fs::read(&path).unwrap();

        // A writer that starts and writes nothing, and then one that does.
        writer(&path, list(int())).finish().unwrap();
        let mut replica = writer(&path, list(int()));
        let change = diff(&ints(&[1]), &ints(&[1, 2]));
        replica.apply(change.as_ref(), &at(1)).unwrap();
        replica.finish().unwrap();

        let after = std::fs::read(&path).unwrap();
        assert!(after.starts_with(&before), "{name}");
        assert_eq!(follower.take().unwrap(), Some(ints(&[1, 2])), "{name}");
        let rows = read(&open(&path, false)).unwrap();
        assert_eq!(rows, [Value::Int(1), Value::Int(2)]);
        assert_eq!(read(&open(&path, true)).unwrap().len(), 2);
    }
}

#[test]
fn a_second_writer_is_refused_while_the_first_writes() {
    let path = directory("two").join("x.changes");
    let mut first = writer(&path, list(int()));
    first.reset(&ints(&[1]), &at(0)).unwrap();
    let rows: Vec<i64> = (0..100_000).collect();
    let value = ints(&rows);
    let writing = std::thread::spawn(move || first.reset(&value, &at(1)).map(|()| first));
    std::thread::sleep(Duration::from_millis(30));
    let mut second = package().keep(options(&path)).unwrap();
    let shape = Shape {
        ty: list(int()),
        key: None,
        grows: false,
    };
    let error = second.begin(&shape).unwrap_err();
    assert!(error.0.contains("another writer is writing"), "{error}");
    let _first = writing.join().unwrap().unwrap();
    assert_eq!(read(&open(&path, false)).unwrap().len(), rows.len());
}

/// The machine stops: a message a follower read is lost.
#[test]
fn a_message_lost_after_it_was_read_is_noticed() {
    let path = directory("lost").join("x.changes");
    let mut replica = writer(&path, list(int()));
    replica.reset(&ints(&[1]), &at(0)).unwrap();
    let before = std::fs::read(&path).unwrap();
    let change = diff(&ints(&[1]), &ints(&[1, 2]));
    replica.apply(change.as_ref(), &at(1)).unwrap();
    replica.finish().unwrap();
    let mut follower = Follower::new(&path, None);
    follower.take().unwrap();

    std::fs::write(&path, &before).unwrap();
    let mut replica = writer(&path, list(int()));
    let change = diff(&ints(&[1]), &ints(&[1, 3]));
    replica.apply(change.as_ref(), &at(2)).unwrap();
    replica.finish().unwrap();
    let mut resumed = Follower::new(&path, follower.position.as_ref());
    let error = resumed.take().unwrap_err();
    assert!(error.0.contains("does not hold message n=1"), "{error}");
}

/// A message that only moves positions, at the end of a chunk read, is not the
/// end of the log.
#[test]
fn raw_reads_to_the_end() {
    let dir = directory("raw-end");
    let text = NqlType::primitive(&PrimitiveType::new("text"), false);
    let texts = |rows: &[(i64, String)]| {
        Held::List(Rows::from_keyed(rows.iter().map(|(n, t)| {
            let key = Key::of_value(&Value::Int(*n));
            let value = Held::Value(Value::Text(t.as_str().into()));
            (key.clone(), key, value)
        })))
    };
    for pad in 0..12 {
        let path = dir.join(format!("{pad}.changes"));
        let mut replica = writer(&path, list(text.clone()));
        let mut rows = Vec::new();
        let mut last = texts(&rows);
        replica.reset(&last, &at(0)).unwrap();
        for n in 1..400i64 {
            if n % 2 == 0 {
                replica.apply(None, &at(n)).unwrap();
            } else {
                rows.push((n, "x".repeat(900 + pad)));
                let new = texts(&rows);
                replica.apply(diff(&last, &new).as_ref(), &at(n)).unwrap();
                last = new;
            }
        }
        replica.finish().unwrap();
        assert_eq!(read(&open(&path, true)).unwrap().len(), rows.len(), "{pad}");
    }
}

/// `sort` with a descending key, kept as a log.
#[test]
fn a_descending_sort_is_kept_and_read() {
    let dir = directory("sorted");
    let input = dir.join("in.ndjson");
    std::fs::write(&input, "{\"id\":3}\n{\"id\":1}\n{\"id\":2}\n").unwrap();
    let mut session = nql::session::Session::new().with(nql_json::package());
    let input = Options::at(input.to_str().unwrap());
    session.open("d", "json", input).unwrap();
    let prepared = session.prepare("sort(d, by: desc(id::int))").unwrap();
    let mut following = prepared.follow(Run::new()).unwrap();
    let path = dir.join("out.changes");
    let mut replica = package().keep(options(&path)).unwrap();
    replica.begin(following.shape()).unwrap();
    loop {
        let moved = following.next(Duration::from_millis(50)).unwrap();
        if let Some(Change::Set(value)) = &moved.change {
            replica.reset(value, &at(0)).unwrap();
            break;
        }
    }
    replica.finish().unwrap();
    assert_eq!(read(&open(&path, false)).unwrap().len(), 3);
}

/// As deep as a source's values may be, read directly and by a follower's own
/// thread.
#[test]
fn a_deep_value_is_read() {
    let nest = |leaf: i64| {
        (0..511).fold(Value::Int(leaf), |v, _| {
            Value::Object(Arc::new(Object::from_pairs([("k", v)])))
        })
    };
    let ty = primitive(&PrimitiveType::new("dynamic"));
    let path = directory("deep").join("x.changes");
    let mut replica = writer(&path, ty);
    let (one, two) = (Held::Value(nest(1)), Held::Value(nest(2)));
    replica.reset(&one, &at(0)).unwrap();
    replica.apply(diff(&one, &two).as_ref(), &at(1)).unwrap();
    replica.finish().unwrap();
    assert_eq!(read(&open(&path, false)).unwrap(), [nest(2)]);
    let mut session = nql::session::Session::new().with(crate::package());
    let input = Options::at(path.to_str().unwrap());
    session.open("d", "changes", input).unwrap();
    let prepared = session.prepare("d").unwrap();
    let mut following = prepared.follow(Run::new()).unwrap();
    while following
        .next(Duration::from_millis(20))
        .unwrap()
        .change
        .is_none()
    {}
}

/// A message says when its source committed it, to a follower, to a replica of
/// what is followed, and as a raw row.
#[test]
fn messages_say_when() {
    let dir = directory("time");
    let path = dir.join("x.changes");
    let when = |text: &str| Timestamp::parse(text).unwrap().0;
    let time = when("2026-12-26T17:30:00Z");
    let mut replica = writer(&path, list(int()));
    replica.reset(&ints(&[1]), &at(0)).unwrap();
    let change = diff(&ints(&[1]), &ints(&[1, 2]));
    replica.at_time(Some(time));
    replica.apply(change.as_ref(), &at(1)).unwrap();
    replica.apply(None, &at(2)).unwrap();
    replica.finish().unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(
        text.contains(r#""time":"2026-12-26T17:30:00Z","change""#),
        "{text}"
    );

    let times: Vec<Value> = read(&open(&path, true))
        .unwrap()
        .into_iter()
        .map(|row| match row {
            Value::Struct(fields) => fields[2].clone(),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(times, [Value::Null, Value::Timestamp(time)]);

    let mut session = nql::session::Session::new().with(crate::package());
    let input = Options::at(path.to_str().unwrap()).with("raw", true);
    session.open("d", "changes", input).unwrap();
    let prepared = session.prepare("d").unwrap();
    let mut following = prepared.follow(Run::new()).unwrap();
    let moved = loop {
        let moved = following.next(Duration::from_millis(20)).unwrap();
        if moved.change.is_some() {
            break moved;
        }
    };
    assert_eq!(moved.time, Some(time));
}
