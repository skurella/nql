//! What a review found in reading, following and keeping topics.

mod common;

use std::collections::BTreeMap;
use std::time::Duration;

use common::*;
use nql::change::{apply, Held};
use nql::package::prelude::*;
use nql::package::RowChange;
use nql::session::Session;
use rdkafka::producer::Producer;

fn numbers(value: &Value) -> Vec<i64> {
    let Value::List(rows) = value else {
        panic!("{value:?}")
    };
    rows.iter()
        .map(|r| match r {
            Value::Int(n) => *n,
            o => panic!("{o:?}"),
        })
        .collect()
}

fn session(brokers: &str, topic: &str, options: &[(&str, &str)]) -> Session {
    let mut session = Session::new().with(nql_kafka::package());
    let base = Options::at(&format!("kafka://{brokers}/{topic}"));
    let options = options.iter().fold(base, |o, (k, v)| o.with(k, *v));
    session.open("t", "kafka", options).unwrap();
    session
}

/// Follows until caught up and quiet; the value, or the error.
fn followed(session: &Session, query: &str) -> std::result::Result<Value, String> {
    let prepared = session.prepare(query).unwrap();
    let mut following = prepared.follow(Run::new()).unwrap();
    let mut value = Held::Value(Value::Null);
    let mut quiet = 0;
    loop {
        let moved = following.next(NOW).map_err(|e| e.to_string())?;
        if let Some(e) = moved.error {
            return Err(e.to_string());
        }
        match moved.change {
            Some(change) => {
                value = apply(&value, &change).unwrap();
                quiet = 0;
            }
            None if moved.caught_up => quiet += 1,
            None => {}
        }
        if quiet > 4 {
            return Ok(value.to_value());
        }
    }
}

fn event(before: &str, after: &str, op: &str) -> String {
    format!("{{\"before\":{before},\"after\":{after},\"op\":\"{op}\",\"ts_ms\":1}}")
}

const NAMES: &[(&str, &str)] = &[
    ("format", "debezium"),
    ("key", "id"),
    ("type", "struct(id: int, name: text?)"),
];

/// A topic written by transactions whose records retention has all deleted: the
/// position is before the last commit marker.
#[test]
fn a_position_before_a_commit_marker_goes_on_after_retention() {
    let Some(brokers) = brokers() else { return };
    let topic = create(&brokers, "fx-marker", 1);
    let w = Duration::from_secs(30);
    let writer = producer(&brokers, Some(&unique("fx-w")));
    writer.begin_transaction().unwrap();
    for n in ["1", "2"] {
        send(&writer, &topic, &sent(0, n));
    }
    writer.commit_transaction(w).unwrap();
    let source = source(&brokers, &topic, Options::new());
    let mut rows = BTreeMap::new();
    let position = appended(&mut *follow(&source, None), &mut rows, 2);
    delete_records(&brokers, &topic, 0, 3);
    let feed = source.reader.feed().unwrap();
    let wanted = [Wanted {
        table: feed.table.clone(),
        fields: None,
    }];
    let opened = feed.log.open(&wanted, Some(&position), &Run::new());
    assert!(
        opened.is_ok(),
        "nothing was lost, at {position:?}: {}",
        opened.err().unwrap()
    );
}

fn delete_topic(brokers: &str, topic: &str) {
    let admin: rdkafka::admin::AdminClient<rdkafka::client::DefaultClientContext> =
        rdkafka::ClientConfig::new()
            .set("bootstrap.servers", brokers)
            .create()
            .unwrap();
    futures_executor::block_on(admin.delete_topics(&[topic], &rdkafka::admin::AdminOptions::new()))
        .unwrap();
}

fn create_named(brokers: &str, topic: &str, partitions: i32) {
    use rdkafka::admin::*;
    let admin: AdminClient<rdkafka::client::DefaultClientContext> = rdkafka::ClientConfig::new()
        .set("bootstrap.servers", brokers)
        .create()
        .unwrap();
    let new = NewTopic::new(topic, partitions, TopicReplication::Fixed(1));
    for _ in 0..50 {
        let made =
            futures_executor::block_on(admin.create_topics([&new], &AdminOptions::new())).unwrap();
        if made[0].is_ok() {
            return;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    panic!("not made");
}

/// Deleted and made again while the run was down, and as long as before.
#[test]
fn a_topic_made_again_is_not_read_on() {
    let Some(brokers) = brokers() else { return };
    let topic = create(&brokers, "fx-again", 1);
    produce(&brokers, &topic, ["1", "2", "3"].map(|v| sent(0, v)));
    let source = source(&brokers, &topic, Options::new());
    let mut rows = BTreeMap::new();
    let position = appended(&mut *follow(&source, None), &mut rows, 3);
    delete_topic(&brokers, &topic);
    create_named(&brokers, &topic, 1);
    produce(
        &brokers,
        &topic,
        ["10", "20", "30", "40", "50"].map(|v| sent(0, v)),
    );
    let feed = source.reader.feed().unwrap();
    let wanted = [Wanted {
        table: feed.table.clone(),
        fields: None,
    }];
    let opened = feed.log.open(&wanted, Some(&position), &Run::new());
    if let Ok(mut commits) = opened {
        let mut rows = BTreeMap::new();
        appended(&mut *commits, &mut rows, 1);
        panic!("no error, and only {:?} of 10 to 50", rows.values());
    }
}

/// The same while it is followed.
#[test]
fn a_topic_made_again_while_followed_ends_the_following() {
    let Some(brokers) = brokers() else { return };
    let topic = create(&brokers, "fx-live", 1);
    produce(&brokers, &topic, ["1", "2", "3"].map(|v| sent(0, v)));
    let source = source(&brokers, &topic, Options::new());
    let mut rows = BTreeMap::new();
    let mut commits = follow(&source, None);
    appended(&mut *commits, &mut rows, 3);
    delete_topic(&brokers, &topic);
    create_named(&brokers, &topic, 1);
    produce(
        &brokers,
        &topic,
        ["10", "20", "30", "40", "50"].map(|v| sent(0, v)),
    );
    let mut got = vec![];
    let started = std::time::Instant::now();
    while started.elapsed() < Duration::from_secs(15) {
        match commits.next(NOW) {
            Err(e) => {
                println!("said: {e}, after {got:?}");
                assert!(got.is_empty() || got.len() == 5, "{got:?}");
                return;
            }
            Ok(c) => {
                for (_, c) in c.changes {
                    if let TableChange::Append { rows, .. } = c {
                        got.extend(rows.into_iter().map(|r| r.1))
                    }
                }
            }
        }
    }
    panic!("no error, and {got:?} of 10 to 50");
}

/// A second partition while a query that needs growing rows runs.
#[test]
fn a_followed_topic_that_gets_a_partition_goes_on() {
    let Some(brokers) = brokers() else { return };
    let topic = create(&brokers, "fx-more", 1);
    produce(&brokers, &topic, ["1", "2"].map(|v| sent(0, v)));
    let s = session(&brokers, &topic, &[("type", "int")]);
    let prepared = s.prepare("t[:4]").unwrap();
    let mut following = prepared.follow(Run::new()).unwrap();
    while !following.next(NOW).unwrap().caught_up {}
    add_partitions(&brokers, &topic, 2);
    produce(&brokers, &topic, [sent(1, "100")]);
    let started = std::time::Instant::now();
    while started.elapsed() < Duration::from_secs(5) {
        following.next(NOW).unwrap();
    }
    produce(&brokers, &topic, [sent(0, "3")]);
    while started.elapsed() < Duration::from_secs(8) {
        following.next(NOW).expect("goes on");
    }
    let one = prepared.run().unwrap();
    assert_eq!(following.value().unwrap().to_value(), one);
}

/// A truncate, in another partition than the rows.
#[test]
fn a_truncate_in_another_partition_than_the_rows() {
    let Some(brokers) = brokers() else { return };
    let topic = create(&brokers, "fx-trunc", 2);
    let (a, t, b) = (
        event("null", "{\"id\":1,\"name\":\"a\"}", "c"),
        event("null", "null", "t"),
        event("null", "{\"id\":2,\"name\":\"b\"}", "c"),
    );
    let at = |p, v, m: i64| Sent {
        time: 1_700_000_000_000 + m * 60_000,
        ..sent(p, v)
    };
    produce(&brokers, &topic, [at(1, &a, 0), at(0, &t, 1), at(1, &b, 2)]);
    let s = session(&brokers, &topic, NAMES);
    let one = s.prepare("t.id").unwrap().run().unwrap();
    let follow = followed(&s, "t.id");
    println!("one run {one:?}, followed {follow:?}");
    assert_eq!(numbers(&one), [2]);
    assert_eq!(follow, Ok(one));
}

/// A row whose events a compaction has dropped but the last, which does not
/// send a field.
#[test]
fn a_field_not_sent_of_a_row_not_known_is_the_same_followed() {
    let Some(brokers) = brokers() else { return };
    let topic = create(&brokers, "fx-toast", 1);
    let e = event(
        "null",
        "{\"id\":1,\"name\":\"__debezium_unavailable_value\"}",
        "u",
    );
    produce(&brokers, &topic, [sent(0, &e)]);
    let s = session(&brokers, &topic, NAMES);
    let one = s.prepare("t.name").unwrap().run();
    let follow = followed(&s, "t.name");
    println!("one run {one:?}, followed {follow:?}");
    assert_eq!(one.is_ok(), follow.is_ok());
}

/// Events that come twice, where the follower was restarted between them.
#[test]
fn events_that_come_again_after_a_restart_change_nothing() {
    let Some(brokers) = brokers() else { return };
    let topic = create(&brokers, "fx-twice", 1);
    let c = event("null", "{\"id\":1,\"name\":\"a\"}", "c");
    let d = event("{\"id\":1,\"name\":\"a\"}", "null", "d");
    produce(&brokers, &topic, [sent(0, &c)]);
    let s = session(&brokers, &topic, NAMES);
    let source = s.source("t").unwrap();
    let mut commits = follow(&source, None);
    let position = loop {
        let c = commits.next(NOW).unwrap();
        if c.caught_up {
            break c.position;
        }
    };
    drop(commits);
    produce(&brokers, &topic, [sent(0, &c), sent(0, &d), sent(0, &d)]);
    let mut commits = follow(&source, position.as_ref());
    let mut changes = vec![];
    loop {
        let c = commits.next(NOW).unwrap();
        for (_, c) in c.changes {
            if let TableChange::Rows(r) = c {
                changes.extend(r)
            }
        }
        if c.caught_up {
            break;
        }
    }
    // Each event says how its row is now, so the second and the third are
    // right whatever was there.
    let kinds: String = changes
        .iter()
        .map(|c| match c {
            RowChange::Put { .. } => 'p',
            RowChange::Discard(_) => 'd',
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(kinds, "pdd");
}

/// Keys that are one in NQL but written in two ways.
#[test]
fn a_key_written_in_two_ways_is_one_row_followed_or_not() {
    let Some(brokers) = brokers() else { return };
    let topic = create(&brokers, "fx-forms", 1);
    let e = [
        event("null", "{\"id\":1.0,\"name\":\"a\"}", "c"),
        event("null", "{\"id\":1.00,\"name\":\"b\"}", "u"),
    ];
    produce(&brokers, &topic, e.iter().map(|e| sent(0, e)));
    let mut differ = vec![];
    for ty in ["decimal", "dynamic", "float"] {
        let ty = format!("struct(id: {ty}, name: text?)");
        let s = session(
            &brokers,
            &topic,
            &[("format", "debezium"), ("key", "id"), ("type", &ty)],
        );
        let one = s.prepare("t.name").unwrap().run().unwrap();
        let follow = followed(&s, "t.name");
        println!("{ty}: one run {one:?}, followed {follow:?}");
        if follow != Ok(one) {
            differ.push(ty)
        }
    }
    assert!(differ.is_empty(), "{differ:?}");
}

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

fn state(dir: &std::path::Path) -> Box<dyn nql::package::StateStore> {
    struct File(std::path::PathBuf, BTreeMap<(String, Vec<u8>), Vec<u8>>);
    impl nql::package::StateStore for File {
        fn load(&mut self) -> nql::package::Result<Vec<nql::maintain::Stored>> {
            let mem = MEM.lock().unwrap();
            self.1 = mem.get(&self.0).cloned().unwrap_or_default();
            Ok(self
                .1
                .iter()
                .map(|((n, k), v)| (n.clone(), k.clone(), v.clone()))
                .collect())
        }
        fn commit(&mut self, changes: Vec<nql::maintain::Entry>) -> nql::package::Result<()> {
            for c in changes {
                match c.value {
                    Some(v) => {
                        self.1.insert((c.node, c.key), v);
                    }
                    None => {
                        self.1.remove(&(c.node, c.key));
                    }
                }
            }
            MEM.lock().unwrap().insert(self.0.clone(), self.1.clone());
            Ok(())
        }
    }
    type Entries = BTreeMap<(String, Vec<u8>), Vec<u8>>;
    static MEM: std::sync::Mutex<BTreeMap<std::path::PathBuf, Entries>> =
        std::sync::Mutex::new(BTreeMap::new());
    Box::new(File(dir.to_path_buf(), BTreeMap::new()))
}

/// One run of a view kept with a state, until `quiet` steps bring nothing.
fn run_view(s: &Session, query: &str, sink: &str, name: &str) -> std::result::Result<(), String> {
    let prepared = s.prepare(query).unwrap();
    let mut keeping =
        nql::session::Keeping::new(nql_kafka::package().keep(Options::at(sink)).unwrap());
    keeping.state = Some(state(std::path::Path::new(name)));
    let mut kept = prepared
        .keep(Run::new(), keeping)
        .map_err(|e| e.to_string())?;
    let mut quiet = 0;
    while quiet < 5 {
        let moved = kept.next(NOW).map_err(|e| e.to_string())?;
        if let Some(e) = moved.error {
            return Err(e.to_string());
        }
        quiet = if moved.change.is_none() && moved.caught_up {
            quiet + 1
        } else {
            0
        };
    }
    kept.finish().map_err(|e| e.to_string())?;
    Ok(())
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

fn docker(args: &[&str]) {
    assert!(std::process::Command::new("docker")
        .args(args)
        .stdout(std::process::Stdio::null())
        .status()
        .unwrap()
        .success());
}

/// Gone for a while as rows wait at the producer. It pauses its broker, so
/// that is one of its own: `NQL_TEST_KAFKA_PAUSE=localhost:9093=CONTAINER`.
#[test]
fn a_broker_that_is_away_is_no_quiet_partition() {
    let Ok(own) = std::env::var("NQL_TEST_KAFKA_PAUSE") else {
        return;
    };
    let (brokers, container) = own.split_once('=').expect("BROKERS=CONTAINER");
    let brokers = brokers.to_string();
    let topic = create(&brokers, "fx-away", 1);
    let secs = || {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64
    };
    let row = |n: i64, at: i64| {
        format!(
            "{{\"n\":{n},\"ts\":\"{}\"}}",
            nql::types::time::Timestamp { secs: at, nanos: 0 }.format(true)
        )
    };
    let s = session(
        &brokers,
        &topic,
        &[
            ("type", "struct(n: int, ts: timestamp)"),
            ("event_time", "ts"),
            ("lateness", "2s"),
            ("idle", "4s"),
        ],
    );
    let source = s.source("t").unwrap();
    produce(&brokers, &topic, [sent(0, &row(0, secs()))]);
    let mut commits = follow(&source, None);
    let mut got = 0;
    let mut take = |commits: &mut Box<dyn Commits>, for_: u64| {
        let started = std::time::Instant::now();
        let mut caught_up = true;
        while started.elapsed() < Duration::from_secs(for_) {
            let c = commits
                .next(NOW)
                .expect("a broker that is away for a while");
            caught_up = c.caught_up;
            for (_, c) in c.changes {
                if let TableChange::Append { rows, .. } = c {
                    got += rows.len()
                }
            }
        }
        (got, caught_up)
    };
    println!("{:?}", take(&mut commits, 2));
    docker(&["pause", container]);
    let writer = producer(&brokers, None);
    // A row a second goes on being produced; the client sends them later.
    for n in 0..12 {
        send(&writer, &topic, &sent(0, &row(n + 1, secs())));
        println!(
            "away: {:?}, watermark {:?}",
            take(&mut commits, 1),
            commits.watermark().map(|w| w.secs - secs())
        );
    }
    docker(&["unpause", container]);
    writer.flush(Duration::from_secs(60)).unwrap();
    let got = take(&mut commits, 8);
    assert_eq!(got.0, 13, "{:?}", s.set_aside());
}

/// A dimension's schema: an array of dates, a time, a toasted list.
#[test]
fn encoded_values_inside_arrays_are_decoded() {
    let Some(brokers) = brokers() else { return };
    let topic = create(&brokers, "fx-array", 1);
    let date = "{\"type\":\"int32\",\"name\":\"io.debezium.time.Date\"}";
    let after = format!("{{\"type\":\"struct\",\"field\":\"after\",\"fields\":[{{\"field\":\"id\",\"type\":\"int32\"}},{{\"field\":\"days\",\"type\":\"array\",\"items\":{date}}}]}}");
    let message = format!("{{\"schema\":{{\"type\":\"struct\",\"fields\":[{after}]}},\"payload\":{{\"after\":{{\"id\":1,\"days\":[20454]}},\"op\":\"c\"}}}}");
    let toast = event(
        "null",
        "{\"id\":1,\"days\":[\"__debezium_unavailable_value\"]}",
        "u",
    );
    produce(&brokers, &topic, [sent(0, &message)]);
    let s = session(
        &brokers,
        &topic,
        &[
            ("format", "debezium"),
            ("key", "id"),
            ("type", "struct(id: int, days: list(date))"),
        ],
    );
    let one = s.prepare("t.days").unwrap().run();
    println!("{one:?}");
    produce(&brokers, &topic, [sent(0, &toast)]);
    let s = session(
        &brokers,
        &topic,
        &[
            ("format", "debezium"),
            ("key", "id"),
            ("type", "struct(id: int, days: list(text))"),
        ],
    );
    println!("{:?}", s.prepare("t.days").unwrap().run());
    assert!(one.is_ok());
}

type Kept = std::sync::Arc<std::sync::Mutex<(Option<Held>, Option<Value>)>>;

struct Place(Kept);

impl Replica for Place {
    fn begin(&mut self, _: &Shape) -> nql::package::Result<Option<Positions>> {
        Ok(self.0.lock().unwrap().1.clone())
    }
    fn reset(&mut self, value: &Held, at: &Positions) -> nql::package::Result<()> {
        *self.0.lock().unwrap() = (Some(value.clone()), Some(at.clone()));
        Ok(())
    }
    fn apply(
        &mut self,
        change: Option<&nql::change::Change>,
        at: &Positions,
    ) -> nql::package::Result<()> {
        let mut kept = self.0.lock().unwrap();
        if let Some(change) = change {
            kept.0 = Some(apply(kept.0.as_ref().unwrap(), change).unwrap())
        }
        kept.1 = Some(at.clone());
        Ok(())
    }
    fn finish(&mut self) -> nql::package::Result<Written> {
        Ok(Written { rows: 0, to: None })
    }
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
