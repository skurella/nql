use std::io::Write;
use std::path::Path;
use std::time::Duration;

use nql::change::random::{self, Rng};
use nql::change::{apply, diff, Change, Held, Key, Rows};
use nql::package::prelude::*;
use nql::package::testing::read;

use super::{directory, object};
use crate::package;

const SOON: Duration = Duration::from_millis(20);

fn int() -> NqlType {
    primitive(&PrimitiveType::new("int"))
}

fn order() -> NqlType {
    let status = primitive(&PrimitiveType::new("text"));
    NqlType::structure(vec![field("id", int()), field("status", status)], false)
}

fn row(id: i64, status: &str) -> Value {
    Value::Struct(vec![Value::Int(id), Value::Text(status.into())])
}

/// Orders by id.
fn orders(rows: &[(i64, &str)]) -> Held {
    let ty = order();
    let rows = rows.iter().map(|&(id, status)| {
        let key = Key::of_value(&Value::Int(id));
        (key.clone(), key, Held::new(row(id, status), &ty))
    });
    Held::List(Rows::from_keyed(rows))
}

fn shape(ty: NqlType) -> Shape {
    Shape {
        ty,
        key: Some(vec!["id".to_string()]),
        grows: false,
    }
}

fn at(n: i64) -> Value {
    object(&[("db", Value::Int(n))])
}

fn options(path: &Path) -> Options {
    Options::at(path.to_str().unwrap())
}

fn open(path: &Path, raw: bool) -> Source {
    let named = |name: &str| Ok(primitive(&PrimitiveType::new(name)));
    let options = options(path).with("raw", raw);
    package().open(options, &Context::new(&named)).unwrap()
}

/// Writes the orders as they were, then as they are after each step.
fn keep(path: &Path, from: i64, states: &[Held]) -> Box<dyn Replica> {
    let mut replica = package().keep(options(path)).unwrap();
    let kept = replica.begin(&shape(list(order()))).unwrap();
    let mut last = None;
    for (n, state) in (from..).zip(states) {
        match &last {
            None => replica.reset(state, &at(n)).unwrap(),
            Some(last) => {
                let change = diff(last, state);
                replica.apply(change.as_ref(), &at(n)).unwrap();
            }
        }
        last = Some(state.clone());
    }
    assert_eq!(kept.is_some(), from > 0);
    replica
}

/// The commits there are now.
fn commits(commits: &mut dyn Commits) -> Vec<Commit> {
    let mut all: Vec<Commit> = Vec::new();
    loop {
        let commit = commits.next(Duration::ZERO).unwrap();
        // Nothing said that was not said before.
        let last = all.last().and_then(|c| c.position.as_ref());
        let same = commit.position.as_ref() == last || commit.position.is_none();
        if commit.changes.is_empty() && same {
            return all;
        }
        all.push(commit);
    }
}

fn follow(source: &Source, from: Option<&Value>) -> nql::package::Result<Box<dyn Commits>> {
    let feed = source.reader.feed().expect("a log has a feed");
    let wanted = Wanted {
        table: feed.table.clone(),
        fields: None,
    };
    feed.log.open(&[wanted], from, &Run::new())
}

/// The value the commits give, over `value`.
fn replay(mut value: Option<Held>, commits: &[Commit]) -> Option<Held> {
    for commit in commits {
        for (_, change) in &commit.changes {
            let TableChange::Change(change) = change else {
                panic!("{change:?}");
            };
            value = Some(match (change, &value) {
                (Change::Set(new), _) => new.clone(),
                (change, Some(value)) => apply(value, change).unwrap(),
                (change, None) => panic!("{change:?} first"),
            });
        }
    }
    value
}

fn states() -> Vec<Held> {
    vec![
        orders(&[(1, "new"), (2, "new")]),
        orders(&[(1, "cancelled"), (2, "new"), (3, "new")]),
        orders(&[(2, "new"), (3, "cancelled")]),
    ]
}

#[test]
fn written_kept_followed_and_resumed() {
    for name in ["x.changes", "x.changes.zst"] {
        let path = directory("kept").join(name);
        let states = states();
        keep(&path, 0, &states[..2]).finish().unwrap();
        assert_eq!(
            read(&open(&path, false)).unwrap(),
            match states[1].to_value() {
                Value::List(rows) => rows,
                other => panic!("{other:?}"),
            }
        );

        // Followed from the start: the value, then what happens to it.
        let source = open(&path, false);
        let mut following = follow(&source, None).unwrap();
        let first = commits(&mut *following);
        assert_eq!(first.len(), 1, "{name}");
        assert_eq!(replay(None, &first), Some(states[1].clone()));
        let position = first[0].position.clone().unwrap();

        // A writer that opens the log again goes on with it.
        let mut replica = package().keep(options(&path)).unwrap();
        let kept = replica.begin(&shape(list(order()))).unwrap();
        assert_eq!(kept, Some(at(1)));
        let change = diff(&states[1], &states[2]);
        replica.apply(change.as_ref(), &at(2)).unwrap();
        replica.apply(None, &at(3)).unwrap();
        replica.finish().unwrap();

        let more = commits(&mut *following);
        assert_eq!(more.len(), 2, "{name}: {more:?}");
        assert!(more[1].changes.is_empty());
        let value = replay(Some(states[1].clone()), &more);
        assert_eq!(value, Some(states[2].clone()));

        let mut resumed = follow(&source, Some(&position)).unwrap();
        assert_eq!(replay(replay(None, &first), &commits(&mut *resumed)), value);
    }
}

#[test]
fn a_torn_end_is_waited_for_and_then_skipped() {
    for name in ["x.changes", "x.changes.zst"] {
        let path = directory("torn").join(name);
        keep(&path, 0, &states()[..2]).finish().unwrap();
        let whole = std::fs::read(&path).unwrap();
        for cut in [1, 9, 30] {
            std::fs::write(&path, &whole[..whole.len() - cut]).unwrap();
            let source = open(&path, false);
            let mut following = follow(&source, None).unwrap();
            let value = replay(None, &commits(&mut *following));
            // Cutting the end of a frame may leave its lines whole.
            if name == "x.changes" {
                assert_eq!(value, Some(states()[0].clone()), "cut {cut}");
            }

            // The writer ends what is torn, and goes on.
            let value = value.expect("a value");
            let mut replica = package().keep(options(&path)).unwrap();
            replica.begin(&shape(list(order()))).unwrap();
            let change = diff(&value, &states()[2]);
            replica.apply(change.as_ref(), &at(5)).unwrap();
            replica.finish().unwrap();
            let source = open(&path, false);
            let mut following = follow(&source, None).unwrap();
            let value = replay(None, &commits(&mut *following));
            assert_eq!(value, Some(states()[2].clone()), "{name}, cut {cut}");
        }
    }
}

#[test]
fn what_is_refused() {
    let path = directory("refused").join("x.changes");
    let states = states();
    let mut replica = keep(&path, 0, &states[..2]);
    let source = open(&path, false);

    // A second writer, through the replica or as an output.
    let mut second = package().keep(options(&path)).unwrap();
    let error = second.begin(&shape(list(order()))).unwrap_err();
    assert!(error.0.contains("another writer is writing"), "{error}");
    let mut output = package().create(options(&path)).unwrap();
    let error = output.begin(&list(order())).unwrap_err();
    assert!(error.0.contains("another writer is writing"), "{error}");

    // Something that takes no lock writes to it: the writer stops.
    let text = std::fs::read_to_string(&path).unwrap();
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap();
    file.write_all(b"{\"n\":2}\n").unwrap();
    let error = replica.apply(None, &at(9)).unwrap_err();
    assert!(error.0.contains("another writer"), "{error}");
    drop(replica);

    // Another type, which leaves the log as it was.
    let kept = std::fs::read(&path).unwrap();
    let mut other = package().keep(options(&path)).unwrap();
    let error = other.begin(&shape(list(int()))).unwrap_err();
    assert!(error.0.contains("is a log of list(struct"), "{error}");
    assert_eq!(std::fs::read(&path).unwrap(), kept);

    // A file that is no log is not written over.
    let other = path.with_file_name("other.changes");
    for content in ["hello", "hello\n"] {
        std::fs::write(&other, content).unwrap();
        let mut replica = package().keep(options(&other)).unwrap();
        assert!(replica.begin(&shape(list(order()))).is_err());
        assert_eq!(std::fs::read_to_string(&other).unwrap(), content);
    }

    // A message missing.
    std::fs::write(&path, format!("{text}{{\"n\":3}}\n")).unwrap();
    let error = read(&source).unwrap_err();
    assert!(error.0.contains("n=3 where n=2 was expected"), "{error}");

    // A position of another stream.
    std::fs::write(&path, &text).unwrap();
    let position = object(&[("stream", Value::Text("77aa".into())), ("n", Value::Int(0))]);
    let mut resumed = follow(&source, Some(&position)).unwrap();
    let error = resumed.next(SOON).unwrap_err();
    assert!(error.0.contains("does not hold message n=0"), "{error}");
}

#[test]
fn a_new_header_starts_over() {
    let dir = directory("restart");
    let states = states();
    keep(&dir.join("one.changes"), 0, &states[..2])
        .finish()
        .unwrap();
    keep(&dir.join("two.changes"), 0, &states[2..])
        .finish()
        .unwrap();
    let one = std::fs::read(dir.join("one.changes")).unwrap();
    let both = dir.join("both.changes");
    std::fs::write(&both, &one).unwrap();
    let source = open(&both, false);
    let mut following = follow(&source, None).unwrap();
    let first = replay(None, &commits(&mut *following));

    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(&both)
        .unwrap();
    file.write_all(&std::fs::read(dir.join("two.changes")).unwrap())
        .unwrap();
    let more = commits(&mut *following);
    assert_eq!(replay(first, &more), Some(states[2].clone()));
}

#[test]
fn large_values_come_in_parts() {
    let dir = directory("parts");
    let rows: Vec<Value> = (0..2500).map(|id| row(id, "new")).collect();

    // A query's result, written in batches.
    let path = dir.join("result.changes");
    let mut writer = package().create(options(&path)).unwrap();
    writer.begin(&list(order())).unwrap();
    for batch in rows.chunks(700) {
        writer.write(batch.to_vec()).unwrap();
    }
    assert_eq!(writer.finish().unwrap().rows, 2500);
    let text = std::fs::read_to_string(&path).unwrap();
    assert_eq!(text.lines().count(), 4);
    assert!(text
        .lines()
        .nth(2)
        .unwrap()
        .starts_with("{\"n\":0,\"set\":{\"from\":[1000,["));
    assert_eq!(read(&open(&path, false)).unwrap(), rows);

    // A kept value, with ids of its own.
    let path = dir.join("kept.changes");
    let held = orders(&(0..2500).map(|id| (id * 2, "new")).collect::<Vec<_>>());
    keep(&path, 0, std::slice::from_ref(&held))
        .finish()
        .unwrap();
    let source = open(&path, false);
    let mut following = follow(&source, None).unwrap();
    assert_eq!(replay(None, &commits(&mut *following)), Some(held));

    // Nothing, and no rows.
    for (ty, rows) in [(list(order()), vec![]), (int(), vec![Value::Int(3)])] {
        let path = dir.join("small.changes");
        let mut writer = package().create(options(&path)).unwrap();
        writer.begin(&ty).unwrap();
        writer.write(rows.clone()).unwrap();
        writer.finish().unwrap();
        assert_eq!(read(&open(&path, false)).unwrap(), rows);
    }
}

#[test]
fn raw_rows() {
    let path = directory("raw").join("x.changes");
    keep(&path, 0, &states()).finish().unwrap();
    let source = open(&path, true);
    let rows = read(&source).unwrap();
    let found: Vec<String> = rows
        .iter()
        .map(|row| {
            let Value::Struct(v) = row else {
                panic!("{row:?}");
            };
            let status = |v: &Value| match v {
                Value::Struct(fields) => format!("{:?}", fields[1]),
                _ => "-".to_string(),
            };
            format!(
                "{:?} {:?} {:?} {} {}",
                v[0],
                v[3],
                v[4],
                status(&v[5]),
                status(&v[6])
            )
        })
        .collect();
    let expected = [
        r#"Int(0) Text("snapshot") Int(1) - Text("new")"#,
        r#"Int(0) Text("snapshot") Int(2) - Text("new")"#,
        r#"Int(1) Text("update") Int(1) Text("new") Text("cancelled")"#,
        r#"Int(1) Text("insert") Int(3) - Text("new")"#,
        r#"Int(2) Text("delete") Int(1) Text("cancelled") -"#,
        r#"Int(2) Text("update") Int(3) Text("new") Text("cancelled")"#,
    ];
    assert_eq!(found, expected);

    // Followed, they only grow.
    let feed = source.reader.feed().unwrap();
    assert!(feed.grows);
    let mut following = follow(&source, None).unwrap();
    let given: usize = commits(&mut *following)
        .iter()
        .flat_map(|commit| &commit.changes)
        .map(|(_, change)| match change {
            TableChange::Append { rows, .. } => rows.len(),
            other => panic!("{other:?}"),
        })
        .sum();
    assert_eq!(given, 6);
}

/// Random changes kept and followed give the value they give applied.
#[test]
fn random_logs() {
    let dir = directory("random");
    for seed in 0..300 {
        let mut rng = Rng::new(seed);
        let shape_of = random::shape(&mut rng, 3);
        let ty = shape_of.ty();
        let path = dir.join(format!("{seed}.changes"));
        let mut replica = package().keep(options(&path)).unwrap();
        replica.begin(&shape(ty.clone())).unwrap();
        let mut value = random::held(&mut rng, &shape_of);
        replica.reset(&value, &at(0)).unwrap();
        for n in 1..8 {
            let change = random::change(&mut rng, &value, &shape_of);
            replica.apply(change.as_ref(), &at(n)).unwrap();
            if let Some(change) = change {
                value = apply(&value, &change).unwrap();
            }
        }
        replica.finish().unwrap();
        let source = open(&path, false);
        let mut following = follow(&source, None).unwrap();
        let found = replay(None, &commits(&mut *following));
        assert_eq!(found, Some(value), "seed {seed}");
        // Not checked against its type: a random `dynamic` may be null.
        let raw = open(&path, true).reader;
        let rows = raw.read(&[Vec::new()], &Request::default(), &Run::new());
        rows.and_then(Batches::collect_rows)
            .unwrap_or_else(|e| panic!("seed {seed}: {e}"));
    }
}
