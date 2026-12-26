mod common;

use common::*;
use nql::package::prelude::*;
use nql::package::RowChange;

const ROW: &str = "struct(id: int, name: text, note: text?)";

fn row(id: i64, name: &str, note: Option<&str>) -> Value {
    let note = note.map_or(Value::Null, |n| Value::Text(n.into()));
    Value::Struct(vec![Value::Int(id), Value::Text(name.into()), note])
}

fn json(id: i64, name: &str, note: &str) -> String {
    format!("{{\"id\":{id},\"name\":\"{name}\",\"note\":{note}}}")
}

#[test]
fn events_are_a_table() {
    let Some(brokers) = brokers() else { return };
    let topic = create(&brokers, "cdc", 1);
    let long = "n".repeat(5000);
    let unavailable = "\"__debezium_unavailable_value\"";
    let events: Vec<(i64, Option<String>)> = vec![
        (
            1,
            event("null", &json(1, "ann", &format!("\"{long}\"")), "r"),
        ),
        (2, event("null", &json(2, "bob", "null"), "c")),
        // The note was not sent: it is as before.
        (
            1,
            event(
                &json(1, "ann", "\"old\""),
                &json(1, "anne", unavailable),
                "u",
            ),
        ),
        // No old row, as under a table's default replica identity.
        (2, event("null", &json(2, "bo", "\"x\""), "u")),
        (3, event("null", &json(3, "cy", "null"), "c")),
        // A delete says which row by the record's key; then its tombstone.
        (2, event("null", "null", "d")),
        (2, None),
        // A change of key: the old one goes, the new one comes.
        (3, event(&json(3, "cy", "null"), "null", "d")),
        (3, None),
        (4, event("null", &json(4, "cy", "null"), "c")),
    ];
    let keys: Vec<String> = events
        .iter()
        .map(|(id, _)| format!("{{\"id\":{id}}}"))
        .collect();
    let records = events.iter().zip(&keys).map(|((_, value), key)| Sent {
        key: Some(key),
        value: value.as_deref(),
        ..sent(0, "")
    });
    produce(&brokers, &topic, records);

    let source = || {
        let options = Options::new().with("format", "debezium").with("type", ROW);
        source(&brokers, &topic, options)
    };
    assert_eq!(
        read(&source()),
        [row(1, "anne", Some("old")), row(4, "cy", None)]
    );

    let feed = source().reader.feed().unwrap();
    assert_eq!(feed.names, Names::Fields(vec!["id".to_string()]));
    assert!(!feed.grows);
    let mut commits = follow(&source(), None);
    let mut changes = Vec::new();
    loop {
        let commit = commits.next(NOW).unwrap();
        for (_, change) in commit.changes {
            match change {
                TableChange::Rows(rows) => changes.extend(rows),
                other => panic!("{other:?}"),
            }
        }
        if commit.caught_up {
            break;
        }
    }
    let kinds: String = changes
        .iter()
        .map(|change| match change {
            RowChange::Insert(_) => 'i',
            RowChange::Update {
                before: Some(_), ..
            } => 'u',
            RowChange::Update { before: None, .. } => 'U',
            RowChange::Delete(_) => 'd',
        })
        .collect();
    assert_eq!(kinds, "iiuUiddi");
    let RowChange::Delete(gone) = &changes[5] else {
        panic!("{changes:?}");
    };
    let Value::Struct(gone) = gone else {
        panic!("{gone:?}");
    };
    assert_eq!(gone[0], Value::Int(2));
}

/// An event, as the JSON converter writes it with its schema.
fn event(before: &str, after: &str, op: &str) -> Option<String> {
    let payload = format!(
        "{{\"before\":{before},\"after\":{after},\"op\":\"{op}\",\"ts_ms\":1,\
         \"source\":{{\"table\":\"t\"}}}}"
    );
    Some(match op {
        "c" => format!("{{\"schema\":{{\"type\":\"struct\"}},\"payload\":{payload}}}"),
        _ => payload,
    })
}

/// Events sent twice, or whose first a compaction has dropped.
#[test]
fn events_that_repeat_or_are_missing() {
    let Some(brokers) = brokers() else { return };
    let topic = create(&brokers, "again", 1);
    let events = [
        // Only a row's last event is left, an update.
        event("null", &json(1, "ann", "null"), "u"),
        event("null", &json(2, "bob", "null"), "c"),
        event("null", &json(2, "bob", "null"), "c"),
        // A delete of a row whose insert is gone.
        event(&json(3, "cy", "null"), "null", "d"),
        // Not sent, and no old row: as it was.
        event(
            "null",
            &json(2, "bo", "\"__debezium_unavailable_value\""),
            "u",
        ),
    ];
    let records = events.iter().map(|value| Sent {
        value: value.as_deref(),
        ..sent(0, "")
    });
    produce(&brokers, &topic, records);
    let options = Options::new()
        .with("format", "debezium")
        .with("type", ROW)
        .with("key", "id");
    let source = source(&brokers, &topic, options);
    assert_eq!(read(&source), [row(1, "ann", None), row(2, "bo", None)]);

    let mut commits = follow(&source, None);
    let mut changes = Vec::new();
    loop {
        let commit = commits.next(NOW).unwrap();
        assert!(commit.time.is_some() || commit.changes.is_empty());
        for (_, change) in commit.changes {
            let TableChange::Rows(rows) = change else {
                panic!("{change:?}");
            };
            changes.extend(rows);
        }
        if commit.caught_up {
            break;
        }
    }
    let [RowChange::Insert(_), RowChange::Insert(_), RowChange::Update { .. }, RowChange::Update { unchanged, .. }] =
        &changes[..]
    else {
        panic!("{changes:?}");
    };
    assert_eq!(unchanged, &[2]);
}
