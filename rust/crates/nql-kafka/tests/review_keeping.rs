//! What a review found in keeping topics, and in what is like it.

mod common;

use std::time::Duration;

use common::views::*;
use common::*;
use nql::package::prelude::*;
use rdkafka::producer::Producer;

#[test]
fn no_message_repeats_a_secret() {
    let Some(brokers) = brokers() else { return };
    let topic = create(&brokers, "fx-secret", 1);
    let try_with = |name: &str, value: serde_json::Value| {
        let mut config = serde_json::Map::new();
        config.insert(name.into(), value);
        let o = Options::at(&format!("kafka://{brokers}/{topic}"))
            .with("config", serde_json::Value::Object(config));
        let read = open(o.clone()).err().map(|e| e.0);
        println!("{name}: {read:?}");
        read.unwrap_or_default()
    };
    let mut leaked = vec![];
    for (name, value) in [
        ("sasl.pasword", "hunter2"),
        ("sasl.password.x", "hunter2"),
        ("security.protocol", "hunter2"),
        ("ssl.key.pem", "hunter2"),
        ("sasl.oauthbearer.client.secret", "hunter2"),
    ] {
        if try_with(name, value.into()).contains("hunter2") {
            leaked.push(name)
        }
    }
    let e = open(Options::at("kafka://user:hunter2@localhost:1/x"))
        .err()
        .unwrap()
        .0;
    println!("{e}");
    if e.contains("hunter2") {
        leaked.push("location")
    }
    assert!(leaked.is_empty(), "{leaked:?}");
}

/// A result that changes, kept in a topic with a state, and started again.
#[test]
fn an_upsert_topic_goes_on_from_a_state() {
    let Some(brokers) = brokers() else { return };
    let topic = create(&brokers, "fx-in", 1);
    let sink = format!("kafka://{brokers}/{}", unique("fx-out"));
    let s = session(&brokers, &topic, &[("type", "struct(k: text, n: int)")]);
    let query = "group(t, by: {k}).{k, total: sum(value.n)}";
    produce(
        &brokers,
        &topic,
        ["{\"k\":\"a\",\"n\":1}", "{\"k\":\"b\",\"n\":2}"].map(|v| sent(0, v)),
    );
    run_view(&s, query, &sink, &topic).unwrap();
    produce(
        &brokers,
        &topic,
        ["{\"k\":\"a\",\"n\":10}"].map(|v| sent(0, v)),
    );
    run_view(&s, query, &sink, &topic).unwrap();
}

/// NaN and null are two groups, and one record key.
#[test]
fn keys_that_json_writes_alike_are_two_records() {
    let Some(brokers) = brokers() else { return };
    let topic = create(&brokers, "fx-nan", 1);
    let sink = unique("fx-out");
    let s = session(&brokers, &topic, &[("type", "struct(k: text?)")]);
    produce(
        &brokers,
        &topic,
        ["{\"k\":null}", "{\"k\":\"nan\"}", "{\"k\":\"inf\"}"].map(|v| sent(0, v)),
    );
    let query = "group(t.{k: k::float?}, by: {k}).{k, n: count(value)}";
    println!("{:?}", s.prepare(query).unwrap().run());
    run_view(&s, query, &format!("kafka://{brokers}/{sink}"), &topic).unwrap();
}

/// The same through a view with a state.
#[test]
fn events_that_come_again_do_not_stop_a_view_with_a_state() {
    let Some(brokers) = brokers() else { return };
    let topic = create(&brokers, "fx-twice", 1);
    let c = event("null", "{\"id\":1,\"name\":\"a\"}", "c");
    produce(&brokers, &topic, [sent(0, &c)]);
    let s = session(&brokers, &topic, NAMES);
    let place = Kept::default();
    let run = || -> std::result::Result<(), String> {
        let mut keeping = nql::session::Keeping::new(Box::new(Place(place.clone())));
        keeping.state = Some(state(std::path::Path::new(&topic)));
        let mut kept = s
            .prepare("t.name")
            .unwrap()
            .keep(Run::new(), keeping)
            .map_err(|e| e.to_string())?;
        for _ in 0..15 {
            let m = kept.next(NOW).map_err(|e| e.to_string())?;
            if let Some(e) = m.error {
                return Err(e.to_string());
            }
        }
        Ok(())
    };
    run().unwrap();
    produce(&brokers, &topic, [sent(0, &c)]);
    println!("unbroken: {:?}", followed(&s, "t.name"));
    let again = [run(), run()];
    println!("{again:?}");
    assert_eq!(again, [Ok(()), Ok(())]);
}

/// One replica left a transaction open among its positions: another starts.
#[test]
fn another_replicas_open_transaction_does_not_hold_a_start() {
    let Some(brokers) = brokers() else { return };
    let topic = create(&brokers, "fx-open-in", 1);
    produce(&brokers, &topic, ["1"].map(|v| sent(0, v)));
    let s = session(&brokers, &topic, &[("type", "int")]);
    let sink = format!("kafka://{brokers}/{}", unique("fx-open-out"));
    run_view(&s, "count(t)", &sink, &topic).unwrap();
    // Killed inside a transaction, as another replica of the cluster.
    let dead = unique("nq.fx-dead");
    let writer = producer(&brokers, Some(&dead));
    writer.begin_transaction().unwrap();
    send(&writer, &format!("nq-positions.{dead}"), &sent(0, "{}"));
    writer.flush(Duration::from_secs(30)).unwrap();
    let started = std::time::Instant::now();
    run_view(&s, "count(t)", &sink, &format!("{topic}-2")).unwrap();
    assert!(started.elapsed() < Duration::from_secs(30), "{started:?}");
}

/// A topic of a log of changes, deleted and made again: what was written to it
/// is not there to go on from.
#[test]
fn a_kept_log_of_changes_made_again_is_not_appended_to_without_its_header() {
    let Some(brokers) = brokers() else { return };
    let topic = create(&brokers, "fx-log-in", 1);
    produce(&brokers, &topic, ["1"].map(|v| sent(0, v)));
    let s = session(&brokers, &topic, &[("type", "int")]);
    let out = create(&brokers, "fx-log-out", 1);
    let run = || {
        let options = Options::at(&format!("kafka://{brokers}/{out}")).with("format", "changes");
        let place = nql_kafka::package().keep(options).unwrap();
        let mut keeping = nql::session::Keeping::new(place);
        keeping.state = Some(state(std::path::Path::new(&out)));
        let prepared = s.prepare("sum(t)").unwrap();
        let mut kept = prepared
            .keep(Run::new(), keeping)
            .map_err(|e| e.to_string())?;
        for _ in 0..10 {
            kept.next(NOW).map_err(|e| e.to_string())?;
        }
        kept.finish().map(drop).map_err(|e| e.to_string())
    };
    run().unwrap();
    // A second commit, so that the state is past what an empty topic holds.
    produce(&brokers, &topic, ["2"].map(|v| sent(0, v)));
    run().unwrap();
    delete_topic(&brokers, &out);
    create_named(&brokers, &out, 1);
    let error = run().unwrap_err();
    assert!(error.contains("not where the state left it"), "{error}");
}

/// A key whose events moved to another partition: they are taken in the order
/// of their times, by one run as by a follower.
#[test]
fn a_key_that_changes_partitions_ends_the_same_followed_or_not() {
    let Some(brokers) = brokers() else { return };
    let topic = create(&brokers, "fx-moved", 2);
    let row = "{\"id\":1,\"name\":\"a\"}";
    let (c, d) = (event("null", row, "c"), event(row, "null", "d"));
    let at = |p, v, m: i64| Sent {
        time: 1_700_000_000_000 + m * 60_000,
        ..sent(p, v)
    };
    produce(&brokers, &topic, [at(1, &c, 0), at(0, &d, 1)]);
    let s = session(&brokers, &topic, NAMES);
    let one = s.prepare("t.id").unwrap().run().unwrap();
    assert_eq!(one, Value::List(Vec::new()));
    assert_eq!(followed(&s, "t.id"), Ok(one));
}

/// The first four rows of a topic that gets another partition: they are not
/// the first any more when a row comes to the old one.
#[test]
fn a_query_that_needs_the_end_of_a_list_says_so_when_a_partition_is_added() {
    let Some(brokers) = brokers() else { return };
    let topic = create(&brokers, "fx-end-in", 1);
    produce(&brokers, &topic, ["1", "2"].map(|v| sent(0, v)));
    let s = session(&brokers, &topic, &[("type", "int")]);
    let sink = format!("kafka://{brokers}/{}", unique("fx-end-out"));
    let options = Options::at(&sink);
    let place = nql_kafka::package().keep(options).unwrap();
    let prepared = s.prepare("t[:4]").unwrap();
    let mut kept = prepared
        .keep(Run::new(), nql::session::Keeping::new(place))
        .unwrap();
    for _ in 0..10 {
        kept.next(NOW).unwrap();
    }
    add_partitions(&brokers, &topic, 2);
    produce(&brokers, &topic, ["100", "101"].map(|v| sent(1, v)));
    let started = std::time::Instant::now();
    while started.elapsed() < Duration::from_secs(5) {
        kept.next(NOW).unwrap();
    }
    produce(&brokers, &topic, ["3"].map(|v| sent(0, v)));
    let started = std::time::Instant::now();
    let error = loop {
        match kept.next(NOW) {
            Err(error) => break error.to_string(),
            Ok(_) => assert!(started.elapsed() < Duration::from_secs(10), "no error"),
        }
    };
    assert!(error.contains("needs where its list ends"), "{error}");
}
