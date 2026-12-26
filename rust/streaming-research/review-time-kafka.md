# Review: time (facts, clock, range) and `nql-kafka`

Of `streaming-spike` at a1827c6. Every finding below was seen to happen, by a test or a command, unless it says "read, not run".
Tests ran against `apache/kafka-native`. Paths are under `rust/crates/`. The tests are `nql/tests/review_facts.rs`,
`nql/tests/review_twice.rs` and `nql-kafka/tests/review_kafka.rs`; what they share is in the appendix.

| # | Severity | Finding | Test |
| --- | --- | --- | --- |
| 1 | high | A topic, a log of changes or a source with facts named twice in a query is two logs under one position: wrong at any moment, rows lost or repeated after a restart | `a_topic_read_twice_and_restarted`, `k20` |
| 2 | high | With `idle`, what came while the run was down is late | `rows_that_came_while…`, `the_clock_does_not…`, `k1` |
| 3 | high | With `idle`, a broker that is away counts as quiet partitions: what waited is late | `k15` |
| 4 | high | A result that changes, kept in a topic with a state, cannot be started again | `k10` |
| 5 | high | A topic deleted and made again: its first records are skipped without a word, followed or restarted | `k3`, `k3b` |
| 6 | high | Values of `config`, passwords among them, are in error messages | `k9` |
| 7 | high | Debezium after a restart: an event that comes twice, or a delete of a row not there, is not the change it is without the restart, and the view stops for good | `k7`, `k21` |
| 8 | high | `unique` by a date or timestamp: SQLite's positions differ after a restart, which is refused | commands |
| 9 | high | `unique` into a topic: past some ten thousand ids the positions exceed a record, and the view stops for good; the cost grows with the square | `k11`, `k12` |
| 10 | medium | Debezium `t` over several partitions: one run and a followed one differ | `k5` |
| 11 | medium | A Debezium key written `1.0` and `1.00`: one run takes it as one row, a followed one fails | `k8` |
| 12 | medium | After retention, a position before a commit marker is refused as deleted, though nothing was lost | `k2` |
| 13 | medium | A field not sent, of a row not known: an error in one run, null when followed; in a list the placeholder is given as data | `k6`, `k17` |
| 14 | medium | Dates and decimals inside a Debezium array are not decoded | `k17` |
| 15 | medium | `unique` and a partition that is new: a copy is kept when followed, not in one run | `a_copy_in_a_partition…` |
| 16 | medium | A replica that dies in a transaction stops every other one of the cluster from starting, for up to 5 minutes | `k16` |
| 17 | medium | Late rows are written to `late:` again after each kill, by each run, and once per mention of the source | commands |
| 18 | medium | A one-partition topic that gets a second one: the followed query ends with an error | `k4` |
| 19 | low | Four smaller ones | |

## 1. A source named twice in one query

**Where:** `nql/src/maintain/sources.rs:238` (`register`), `nql/src/session/follow.rs:247` (`same`) and `:336` (`positions`); `nql-kafka/src/feed.rs:42`, `nql/src/package/facts.rs:558`, `nql-changes/src/read.rs:198` make a new `Arc` in each `feed()`

`{count: count(t), max: max(t)}` has two scans. Two feeds are one source only where their logs are the same `Arc`, and these three
readers make one per call. So the topic is read by two consumers, which do not keep pace: over rows 1, 2, 3… the view gave
`{count: 4000, max: 5500}`, which no input gives. Both logs are stored under the source's name, so a restart gives both the first one's position: at the end
`{count: 27500, max: 30000}` of 30,000 rows (`k20`), or a count of 56 of 40 rows. Nothing says so.

**Fix:** One reader is one source, whatever its feed says: compare the readers' addresses first, and the logs after. The change at the end makes both tests
pass, and `maintain`, `restarting`, `following` and `facts` still do. Besides, `positions` should refuse two logs of one name, and two *links* or names over one topic should be tried.

```rust
#[test]
fn a_topic_read_twice_and_restarted() {
    let mut session = Session::new();
    let ty = nql::package::list(primitive(&PrimitiveType::new("int")));
    session.bind("n", Source::new(ty, Numbers::default()));
    let prepared = session.prepare("{count: count(n), sum: sum(n)}").unwrap();
    let expected = prepared.run().unwrap();
    let (place, state, faults) = (Memory::default(), Memory::default(), Faults::default());
    let keep = || {
        let read = state.clone();
        let mut keeping = Keeping::new(place.replica(&faults));
        keeping.state = Some(Box::new(Replicated::new(state.replica(&faults), move || Ok(read.rows()))));
        prepared.keep(Run::new(), keeping).unwrap()
    };
    // Stopped after 30 ms, once.
    let mut kept = keep();
    let until = std::time::Instant::now() + Duration::from_millis(30);
    while std::time::Instant::now() < until { kept.next(Duration::from_millis(1)).unwrap(); }
    drop(kept);
    let partway = place.0.lock().unwrap().value.as_ref().unwrap().to_value();
    println!("stopped at {partway:?}");
    let mut kept = keep();
    while !kept.next(Duration::from_millis(1)).unwrap().ended {}
    kept.finish().unwrap();
    let value = place.0.lock().unwrap().value.as_ref().unwrap().to_value();
    assert_eq!(value, expected);
}
```
```rust
/// One query that names a topic twice, stopped at different times.
#[test]
fn k20_a_topic_named_twice() {
    let Some(brokers) = brokers() else { return };
    let topic = create(&brokers, "r2-both", 1);
    let values: Vec<String> = (1..=30_000).map(|n| n.to_string()).collect();
    produce(&brokers, &topic, values[..1000].iter().map(|v| sent(0, v)));
    let s = session(&brokers, &topic, &[("type", "int")]);
    let prepared = s.prepare("{count: count(t), max: max(t)}").unwrap();
    let place = Kept::default();
    let feeder = { let (b, t, v) = (brokers.clone(), topic.clone(), values.clone()); std::thread::spawn(move || {
        for some in v[1000..].chunks(500) { produce(&b, &t, some.iter().map(|v| sent(0, v))); std::thread::sleep(Duration::from_millis(20)); } }) };
    let mut torn = 0;
    for run in 0..200 {
        let mut keeping = nql::session::Keeping::new(Box::new(Place(place.clone())));
        keeping.state = Some(state(std::path::Path::new(&topic)));
        let mut kept = prepared.keep(Run::new(), keeping).unwrap();
        // Killed after a few steps.
        for _ in 0..1 + run % 4 { while kept.next(Duration::from_millis(3)).unwrap().change.is_none() { if feeder.is_finished() { break } } }
        let value = place.lock().unwrap().0.as_ref().map(Held::to_value);
        // Row n is n: at every moment the two are one number.
        if let Some(Value::Struct(f)) = &value { if f[0] != f[1] { torn += 1; if torn < 4 { println!("run {run}: {value:?}") } } }
        if feeder.is_finished() { break }
    }
    feeder.join().unwrap();
    let mut keeping = nql::session::Keeping::new(Box::new(Place(place.clone())));
    keeping.state = Some(state(std::path::Path::new(&topic)));
    let mut kept = prepared.keep(Run::new(), keeping).unwrap();
    for _ in 0..20 { kept.next(NOW).unwrap(); }
    kept.finish().unwrap();
    let value = place.lock().unwrap().0.as_ref().unwrap().to_value();
    println!("torn {torn}; at the end {value:?}");
    assert_eq!(value, prepared.run().unwrap());
}
```

## 2. What came while the run was down is late, with `idle`

**Where:** `nql/src/package/facts.rs:408` (`least`), `:418` (`advance`)

`idle` says itself that it counts only once all there was is read, and a partition is only *marked* idle then. But the mark is kept in the position, and `advance` uses it on every commit.
After a restart (or for a consumer that lags behind) the partitions marked idle do not count while the others' backlog moves the watermark to the end, so theirs is late when it comes. Where all were quiet, the
first commit, which over Kafka is empty and not caught up, moves the watermark to the clock. In `k1` a row a second came during twelve seconds down, each stamped as it was sent: 5 of the 12 were late, in both runs of the test.

**Fix:** While a commit is not caught up, all partitions count and the clock does not. With the change at the end all three pass, `k1` twice. `heard` is also measured by the wall clock: one that
jumps, as after a suspend, makes every partition quiet at once. Measure it with `Instant` (read, not run).

```rust
/// Both partitions were quiet when the run stopped. While it was down for an
/// hour both had rows, none late in its partition.
#[test]
fn rows_that_came_while_the_run_was_down_are_not_late() {
    let s = |p: i64, id: i64, at: i64| (p, id, at);
    let log = Script {
        parts: 2,
        commits: Arc::new(vec![
            (vec![s(0, 1, 0), s(1, 2, 0)], true),
            (vec![], true),
            // The backlog, read in three pieces.
            (vec![s(0, 3, 1000), s(0, 4, 2000), s(0, 5, 3600)], false),
            (vec![s(1, 6, 1000), s(1, 7, 2000), s(1, 8, 3600)], true),
        ]),
    };
    let now = Arc::new(Mutex::new(0));
    let facts = [("lateness", "30s".into()), ("idle", "1m".into())];
    let feed = source(&log, &facts, &now).reader.feed().unwrap();
    let mut commits = feed.log.open(&wanted(), None, &Run::new()).unwrap();
    assert_eq!(ids(&commits.next(Duration::ZERO).unwrap()), [1, 2]);
    *now.lock().unwrap() = 61;
    let position = commits.next(Duration::ZERO).unwrap().position.unwrap();
    drop(commits);
    // An hour later.
    *now.lock().unwrap() = 3601;
    let feed = source(&log, &facts, &now).reader.feed().unwrap();
    let mut commits = feed.log.open(&wanted(), Some(&position), &Run::new()).unwrap();
    let mut got = ids(&commits.next(Duration::ZERO).unwrap());
    got.extend(ids(&commits.next(Duration::ZERO).unwrap()));
    assert_eq!(got, [3, 4, 5, 6, 7, 8]);
}
```
```rust
/// The same with one partition, whose first commit after the restart is empty
/// and not yet caught up, as Kafka's often is.
#[test]
fn the_clock_does_not_speak_before_the_backlog_is_read() {
    let log = Script {
        parts: 1,
        commits: Arc::new(vec![
            (vec![(0, 1, 0)], true),
            (vec![], true),
            (vec![], false),
            (vec![(0, 3, 1000), (0, 4, 2000), (0, 5, 3600)], true),
        ]),
    };
    let now = Arc::new(Mutex::new(0));
    let facts = [("lateness", "30s".into()), ("idle", "1m".into())];
    let feed = source(&log, &facts, &now).reader.feed().unwrap();
    let mut commits = feed.log.open(&wanted(), None, &Run::new()).unwrap();
    commits.next(Duration::ZERO).unwrap();
    *now.lock().unwrap() = 61;
    let position = commits.next(Duration::ZERO).unwrap().position.unwrap();
    *now.lock().unwrap() = 3601;
    let feed = source(&log, &facts, &now).reader.feed().unwrap();
    let mut commits = feed.log.open(&wanted(), Some(&position), &Run::new()).unwrap();
    let mut got = ids(&commits.next(Duration::ZERO).unwrap());
    got.extend(ids(&commits.next(Duration::ZERO).unwrap()));
    assert_eq!(got, [3, 4, 5]);
}
```
```rust
/// Quiet, then stopped for twelve seconds in which rows come, each on time.
#[test]
fn k1_idle_and_a_backlog() {
    let Some(brokers) = brokers() else { return };
    let topic = create(&brokers, "r2-idle", 2);
    let secs = || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
    let row = |n: i64, at: i64| {
        let t = nql::types::time::Timestamp { secs: at, nanos: 0 };
        format!("{{\"n\":{n},\"ts\":\"{}\"}}", t.format(true))
    };
    let (a, b) = (row(1, secs()), row(2, secs()));
    produce(&brokers, &topic, [sent(0, &a), sent(1, &b)]);
    let s = session(&brokers, &topic, &[("type", "struct(n: int, ts: timestamp)"), ("event_time", "ts"), ("lateness", "2s"), ("idle", "1s")]);
    let source = s.source("t").unwrap();
    let mut commits = follow(&source, None);
    let started = std::time::Instant::now();
    let mut position = None;
    while started.elapsed() < Duration::from_millis(2500) { position = commits.next(NOW).unwrap().position; }
    drop(commits);
    // While the run is down: a row a second, stamped as it is sent.
    for n in 3..15 {
        produce(&brokers, &topic, [sent((n % 2) as i32, &row(n, secs()))]);
        std::thread::sleep(Duration::from_secs(1));
    }
    let mut commits = follow(&source, position.as_ref());
    let mut rows = BTreeMap::new();
    let started = std::time::Instant::now();
    while started.elapsed() < Duration::from_secs(3) {
        let commit = commits.next(NOW).unwrap();
        for (_, c) in commit.changes {
            if let TableChange::Append { rows: new, .. } = c { rows.extend(new) }
        }
    }
    assert_eq!(rows.len(), 12, "{:?}", s.set_aside());
}
```

## 3. A broker that is away counts as quiet

**Where:** `nql-kafka/src/tail.rs:109` (`caught_up`), `:162` (`Err(error) if passing`)

`end` stays true when the connection is lost, so the log says it has caught up while it can see nothing. With `idle: 4s` and the broker paused for 12 s, the clock moved the watermark and all 12 rows the producer
sent afterwards were late. Beside it, `refresh` can block `next(100 ms)` for up to 10 s while the broker is away (read, not measured).

**Fix:** Say `caught_up` only where the broker has answered lately: on a passing error set every `end` to false, and have it true again by asking for the end offsets (a repeated EOF is not sent for the same offset).

```rust
/// With a broker of its own (R2_BROKER, container r2-kafka): gone for a while
/// as rows wait at the producer.
#[test]
fn k15_a_broker_away_is_no_quiet_partition() {
    let Ok(brokers) = std::env::var("R2_BROKER") else { return };
    let topic = create(&brokers, "r2-away", 1);
    let secs = || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
    let row = |n: i64, at: i64| format!("{{\"n\":{n},\"ts\":\"{}\"}}", nql::types::time::Timestamp { secs: at, nanos: 0 }.format(true));
    let s = session(&brokers, &topic, &[("type", "struct(n: int, ts: timestamp)"), ("event_time", "ts"), ("lateness", "2s"), ("idle", "4s")]);
    let source = s.source("t").unwrap();
    produce(&brokers, &topic, [sent(0, &row(0, secs()))]);
    let mut commits = follow(&source, None);
    let mut got = 0;
    let mut take = |commits: &mut Box<dyn Commits>, for_: u64| {
        let started = std::time::Instant::now();
        let mut caught_up = true;
        while started.elapsed() < Duration::from_secs(for_) {
            let c = commits.next(NOW).expect("a broker that is away for a while");
            caught_up = c.caught_up;
            for (_, c) in c.changes { if let TableChange::Append { rows, .. } = c { got += rows.len() } }
        }
        (got, caught_up)
    };
    println!("{:?}", take(&mut commits, 2));
    docker(&["pause", "r2-kafka"]);
    let writer = producer(&brokers, None);
    // A row a second goes on being produced; the client sends them later.
    for n in 0..12 { send(&writer, &topic, &sent(0, &row(n + 1, secs()))); println!("away: {:?}, watermark {:?}", take(&mut commits, 1), commits.watermark().map(|w| w.secs - secs())); }
    docker(&["unpause", "r2-kafka"]);
    writer.flush(Duration::from_secs(60)).unwrap();
    let got = take(&mut commits, 8);
    assert_eq!(got.0, 13, "{:?}", s.set_aside());
}
```

## 4. An upsert topic with a state cannot be started again

**Where:** `nql-kafka/src/upsert.rs:95`, `nql-kafka/src/replica.rs` (no `holds_positions`), `nql/src/session/kept.rs:336`

A place that holds positions is given no whole value after a restart, only changes. The upsert mode needs the value (`upsert.value`), so the first change after a restart fails: `kafka: a change before the value`. The state
has been committed by then, so each later start fails too, until `--rebuild`. The existing tests call `reset` after `begin`, which `Kept` does not.

**Fix:** `holds_positions` is false for a topic that is upserted: the session then keeps the value and gives it whole, and `replace` writes only what differs. It is asked with the type alone and needs the `Shape` (`grows`). Test each replica through `Kept`, not by hand.

```rust
/// A result that changes, kept in a topic with a state, and started again.
#[test]
fn k10_an_upsert_topic_goes_on_from_a_state() {
    let Some(brokers) = brokers() else { return };
    let topic = create(&brokers, "r2-in", 1);
    let sink = format!("kafka://{brokers}/{}", unique("r2-out"));
    let s = session(&brokers, &topic, &[("type", "struct(k: text, n: int)")]);
    let query = "group(t, by: {k}).{k, total: sum(value.n)}";
    produce(&brokers, &topic, ["{\"k\":\"a\",\"n\":1}", "{\"k\":\"b\",\"n\":2}"].map(|v| sent(0, v)));
    run_view(&s, query, &sink, &topic).unwrap();
    produce(&brokers, &topic, ["{\"k\":\"a\",\"n\":10}"].map(|v| sent(0, v)));
    run_view(&s, query, &sink, &topic).unwrap();
}
```

## 5. A topic made again under its name

**Where:** `nql-kafka/src/feed.rs:47` (`offsets`), `nql-kafka/src/tail.rs:221` (`refresh`)

A position is an offset only. Where the new topic is at least as long, reading goes on in its middle: of 10, 20, 30, 40, 50 only 40 and 50 come, in both tests, without an error.

**Fix:** Keep the topic's id in the position and compare it in `offsets` and in `refresh`. If rdkafka does not give it, keep the time and a hash of the last record taken of each partition, and on opening read that record again; where retention has deleted it, go on.

```rust
/// Deleted and made again while the run was down, and as long as before.
#[test]
fn k3_a_topic_made_again() {
    let Some(brokers) = brokers() else { return };
    let topic = create(&brokers, "r2-again", 1);
    produce(&brokers, &topic, ["1", "2", "3"].map(|v| sent(0, v)));
    let source = source(&brokers, &topic, Options::new());
    let mut rows = BTreeMap::new();
    let position = appended(&mut *follow(&source, None), &mut rows, 3);
    delete_topic(&brokers, &topic);
    create_named(&brokers, &topic, 1);
    produce(&brokers, &topic, ["10", "20", "30", "40", "50"].map(|v| sent(0, v)));
    let feed = source.reader.feed().unwrap();
    let wanted = [Wanted { table: feed.table.clone(), fields: None }];
    let opened = feed.log.open(&wanted, Some(&position), &Run::new());
    if let Ok(mut commits) = opened {
        let mut rows = BTreeMap::new();
        appended(&mut *commits, &mut rows, 1);
        panic!("no error, and only {:?} of 10 to 50", rows.values());
    }
}
```
```rust
/// The same while it is followed.
#[test]
fn k3b_a_topic_made_again_while_followed() {
    let Some(brokers) = brokers() else { return };
    let topic = create(&brokers, "r2-live", 1);
    produce(&brokers, &topic, ["1", "2", "3"].map(|v| sent(0, v)));
    let source = source(&brokers, &topic, Options::new());
    let mut rows = BTreeMap::new();
    let mut commits = follow(&source, None);
    appended(&mut *commits, &mut rows, 3);
    delete_topic(&brokers, &topic);
    create_named(&brokers, &topic, 1);
    produce(&brokers, &topic, ["10", "20", "30", "40", "50"].map(|v| sent(0, v)));
    let mut got = vec![];
    let started = std::time::Instant::now();
    while started.elapsed() < Duration::from_secs(15) {
        match commits.next(NOW) {
            Err(e) => { println!("said: {e}, after {got:?}"); assert!(got.is_empty() || got.len() == 5, "{got:?}"); return }
            Ok(c) => for (_, c) in c.changes { if let TableChange::Append { rows, .. } = c { got.extend(rows.into_iter().map(|r| r.1)) } }
        }
    }
    panic!("no error, and {got:?} of 10 to 50");
}
```

## 6. Secrets in messages

**Where:** `nql-kafka/src/client.rs:39` (`failed`), `:63`, `nql-kafka/src/progress.rs:67`

rdkafka's `ClientConfig` error prints the property's value. `config: {ssl.key.password: hunter2}` in the default build, which has no OpenSSL:

```
error: nq.yaml:2: sources.t: kafka localhost:9092: Client config error: Configuration property "ssl.key.password" not supported in this build: OpenSSL not available at build time ssl.key.password hunter2
```

So does a misspelt `sasl.pasword`. `kafka://user:hunter2@host/t` is printed by every message, as `brokers` is taken as written.

**Fix:** Match `KafkaError::ClientConfig(_, description, name, _)` and leave the value out, for every `create`. Refuse `@` in `brokers`, or pass what is shown through `redact`.

```rust
#[test]
fn k9_secrets() {
    let Some(brokers) = brokers() else { return };
    let topic = create(&brokers, "r2-secret", 1);
    let try_with = |name: &str, value: serde_json::Value| {
        let mut config = serde_json::Map::new();
        config.insert(name.into(), value);
        let o = Options::at(&format!("kafka://{brokers}/{topic}")).with("config", serde_json::Value::Object(config));
        let read = open(o.clone()).err().map(|e| e.0);
        println!("{name}: {read:?}");
        read.unwrap_or_default()
    };
    let mut leaked = vec![];
    for (name, value) in [("sasl.pasword", "hunter2"), ("sasl.password.x", "hunter2"), ("security.protocol", "hunter2"), ("ssl.key.pem", "hunter2"), ("sasl.oauthbearer.client.secret", "hunter2")] {
        if try_with(name, value.into()).contains("hunter2") { leaked.push(name) }
    }
    let e = open(Options::at("kafka://user:hunter2@localhost:1/x")).err().unwrap().0;
    println!("{e}");
    if e.contains("hunter2") { leaked.push("location") }
    assert!(leaked.is_empty(), "{leaked:?}");
}
```

## 7. Debezium events after a restart

**Where:** `nql-kafka/src/feed.rs:109` (`seen: from.is_none()`), `nql/src/maintain/rows.rs` (`Batch::insert`, `keyed`)

Debezium sends events again after its own restart, which `Envelopes::fit` handles by the keys seen. After a restart of the follower the keys are not known and events go through as they are: insert, delete, delete, where the unbroken run gives update, delete.
Through a view with a state (`k21`) the unbroken run goes on and the restarted one ends with `a row of the key 1 is there`, as does each start after it.

**Fix:** The view holds the rows, so let the log say "as this row now is" and "this key is gone", which are right whatever was there: a `RowChange` that puts, and a delete that may find nothing. `seen` then goes, and with it a set of every key.

```rust
/// Events that come twice, where the follower was restarted between them.
#[test]
fn k7_events_twice_after_a_restart() {
    let Some(brokers) = brokers() else { return };
    let topic = create(&brokers, "r2-twice", 1);
    let c = event("null", "{\"id\":1,\"name\":\"a\"}", "c");
    let d = event("{\"id\":1,\"name\":\"a\"}", "null", "d");
    produce(&brokers, &topic, [sent(0, &c)]);
    let s = session(&brokers, &topic, NAMES);
    let source = s.source("t").unwrap();
    let mut commits = follow(&source, None);
    let position = loop { let c = commits.next(NOW).unwrap(); if c.caught_up { break c.position } };
    drop(commits);
    produce(&brokers, &topic, [sent(0, &c), sent(0, &d), sent(0, &d)]);
    let mut commits = follow(&source, position.as_ref());
    let mut changes = vec![];
    loop {
        let c = commits.next(NOW).unwrap();
        for (_, c) in c.changes { if let TableChange::Rows(r) = c { changes.extend(r) } }
        if c.caught_up { break }
    }
    // The table holds the row: as when it is followed on, an update, a delete.
    let kinds: String = changes.iter().map(|c| match c { RowChange::Insert(_) => 'i', RowChange::Update { .. } => 'u', RowChange::Delete(_) => 'd' }).collect();
    assert_eq!(kinds, "ud");
}
```
```rust
/// The same through a view with a state.
#[test]
fn k21_events_twice_and_a_state() {
    let Some(brokers) = brokers() else { return };
    let topic = create(&brokers, "r2-twice", 1);
    let c = event("null", "{\"id\":1,\"name\":\"a\"}", "c");
    produce(&brokers, &topic, [sent(0, &c)]);
    let s = session(&brokers, &topic, NAMES);
    let place = Kept::default();
    let run = || -> std::result::Result<(), String> {
        let mut keeping = nql::session::Keeping::new(Box::new(Place(place.clone())));
        keeping.state = Some(state(std::path::Path::new(&topic)));
        let mut kept = s.prepare("t.name").unwrap().keep(Run::new(), keeping).map_err(|e| e.to_string())?;
        for _ in 0..15 { let m = kept.next(NOW).map_err(|e| e.to_string())?; if let Some(e) = m.error { return Err(e.to_string()) } }
        Ok(())
    };
    run().unwrap();
    produce(&brokers, &topic, [sent(0, &c)]);
    println!("unbroken: {:?}", followed(&s, "t.name"));
    let again = [run(), run()];
    println!("{again:?}");
    assert_eq!(again, [Ok(()), Ok(())]);
}
```

## 8. `unique` by a date or a timestamp, kept in SQLite

**Where:** `nql/src/package/facts.rs:670` (`stored`, `seen`)

`Commit::position` is to be plain and JSON-like, but `seen` holds the ids' own values. SQLite's positions are JSON, so a date comes back as text, and the state's position is not the place's. Any id that JSON does not hold (dates, timestamps, bytes) does so.

```yaml
sources:
  clicks: {path: c.ndjson, package: json, type: "struct(id: int, ts: timestamp, day: date, p: decimal)", event_time: ts, lateness: 1h, unique: [id, day]}
views:
  sq: {query: "group(clicks, by: {day}).{day, n: count(value)}", to: "sqlite:out.db?table=t"}
state: .nq/state
```
```
$ nq run sq      # sq: 1 row, up to date
$ nq run sq
sq: the place is not where the state left it: it was changed or replaced
```
A `.changes` file writes `{"$date": …}` and goes on. Postgres and a topic keep JSON too (not run).

**Fix:** Write an id as the text of its key's bytes (`Key::as_bytes`, `from_bytes`). Better, see 9.


## 9. The ids of `unique` are in every position

**Where:** `nql/src/package/facts.rs:646`, `:670`; `nql-kafka/src/replica.rs` (`commit`)

All ids go into the position of each commit, and a topic's positions are one record: 40,000 rows within `lateness: 1d` give `MessageSizeTooLarge`, on that commit and each after a restart. The position is also built and compared on each poll, so when nothing comes too (read, not measured).
Following took 2.4 s for 50,000 rows, 5.7 s for 100,000 and 19.3 s for 200,000; without `unique`, 6.5 s for 200,000 (debug build).

**Fix:** Keep the ids in the view's state, as a table written by its changes, and leave the offsets, the partitions' times and the watermark in the position.

```rust
/// Rows with ids to remember, kept in a topic: the positions are one record.
#[test]
fn k11_positions_of_many_ids() {
    let Some(brokers) = brokers() else { return };
    let topic = create(&brokers, "r2-ids", 1);
    let sink = format!("kafka://{brokers}/{}", unique("r2-out"));
    let rows: Vec<String> = (0..40_000).map(|n| format!("{{\"id\":{n},\"ts\":\"2026-01-01T00:00:00Z\"}}")).collect();
    produce(&brokers, &topic, rows.iter().map(|v| sent(0, v)));
    let s = session(&brokers, &topic, &[("type", "struct(id: int, ts: timestamp)"), ("event_time", "ts"), ("lateness", "1d"), ("unique", "id")]);
    let started = std::time::Instant::now();
    let ran = run_view(&s, "count(t)", &sink, &topic);
    println!("in {:?}", started.elapsed());
    ran.unwrap();
}
```
```rust
/// How long following takes as the ids to remember grow.
#[test]
fn k12_unique_costs() {
    let Some(brokers) = brokers() else { return };
    for (count, unique_by) in [(50_000, true), (100_000, true), (200_000, true), (200_000, false)] {
        let topic = create(&brokers, "r2-cost", 1);
        let rows: Vec<String> = (0..count).map(|n| format!("{{\"id\":{n},\"ts\":\"2026-01-01T00:00:00Z\"}}")).collect();
        produce(&brokers, &topic, rows.iter().map(|v| sent(0, v)));
        let mut options = vec![("type", "struct(id: int, ts: timestamp)"), ("event_time", "ts"), ("lateness", "1d")];
        if unique_by { options.push(("unique", "id")) }
        let s = session(&brokers, &topic, &options);
        let started = std::time::Instant::now();
        let n = followed(&s, "count(t)").unwrap();
        println!("{count} rows, unique {unique_by}: {n:?} in {:?}", started.elapsed());
    }
}
```

## 10. A truncate over several partitions

**Where:** `nql-kafka/src/read.rs:326` (`table`), `:218` (`Scan`)

One run applies partition 0 whole, then partition 1; following takes the oldest first. A `t` in partition 0 at minute 1, and rows in partition 1 at minutes 0 and 2: one run gives `[1, 2]`, following `[2]`. A row whose key moves between partitions, as after partitions are added, differs likewise (read, not run). Following itself is only in order to within `SLACK_MS`.

**Fix:** Read a table of events through `Tail` in one run too. As records of one second in two partitions have no order, refuse `t` where there is more than one partition, or order it by the event's source position.

```rust
/// A truncate, in another partition than the rows.
#[test]
fn k5_truncate_over_partitions() {
    let Some(brokers) = brokers() else { return };
    let topic = create(&brokers, "r2-trunc", 2);
    let (a, t, b) = (event("null", "{\"id\":1,\"name\":\"a\"}", "c"), event("null", "null", "t"), event("null", "{\"id\":2,\"name\":\"b\"}", "c"));
    let at = |p, v, m: i64| Sent { time: 1_700_000_000_000 + m * 60_000, ..sent(p, v) };
    produce(&brokers, &topic, [at(1, &a, 0), at(0, &t, 1), at(1, &b, 2)]);
    let s = session(&brokers, &topic, NAMES);
    let one = s.prepare("t.id").unwrap().run().unwrap();
    let follow = followed(&s, "t.id");
    println!("one run {one:?}, followed {follow:?}");
    assert_eq!(numbers(&one), [2]);
    assert_eq!(follow, Ok(one));
}
```

## 11. One key written in two ways

**Where:** `nql-kafka/src/debezium.rs:136` (`key_of`, by equality) against `nql/src/maintain/rows.rs:50` (`exact_key`, by the written form)

`{id: 1.0}` created and `{id: 1.00}` updated, `id: decimal`: one run gives one row, following fails with `no row of the key 1`. `dynamic` and `float` agree, since JSON's 1.00 is read as 1.0 there.

**Fix:** Use one of the two everywhere. For the declared key of a feed, equality in NQL is the meaning a query sees; the exact form is needed only for `Names::Whole`.

```rust
/// Keys that are one in NQL but written in two ways.
#[test]
fn k8_a_key_written_in_two_ways() {
    let Some(brokers) = brokers() else { return };
    let topic = create(&brokers, "r2-forms", 1);
    let e = [event("null", "{\"id\":1.0,\"name\":\"a\"}", "c"), event("null", "{\"id\":1.00,\"name\":\"b\"}", "u")];
    produce(&brokers, &topic, e.iter().map(|e| sent(0, e)));
    let mut differ = vec![];
    for ty in ["decimal", "dynamic", "float"] {
        let ty = format!("struct(id: {ty}, name: text?)");
        let s = session(&brokers, &topic, &[("format", "debezium"), ("key", "id"), ("type", &ty)]);
        let one = s.prepare("t.name").unwrap().run().unwrap();
        let follow = followed(&s, "t.name");
        println!("{ty}: one run {one:?}, followed {follow:?}");
        if follow != Ok(one) { differ.push(ty) }
    }
    assert!(differ.is_empty(), "{differ:?}");
}
```

## 12. A position before a commit marker

**Where:** `nql-kafka/src/tail.rs:206` (`next = offset + 1`), `nql-kafka/src/feed.rs:74`

After a transaction the position is that of the marker, 2, not the end, 3. Retention then deletes all, the partition starts at 3, and a restart is refused: `offset 2 has been deleted`. Any topic that nq writes and that rests longer than its retention does this. An aborted transaction or a compacted tail leaves the same gap (read, not run).

**Fix:** At the end of a partition, and with no record at hand, move `next` to the end offset of the read-committed fetch.

```rust
/// A topic written by transactions whose records retention has all deleted: the
/// position is before the last commit marker.
#[test]
fn k2_retention_after_a_transaction() {
    let Some(brokers) = brokers() else { return };
    let topic = create(&brokers, "r2-marker", 1);
    let w = Duration::from_secs(30);
    let writer = producer(&brokers, Some(&unique("r2-w")));
    writer.begin_transaction().unwrap();
    for n in ["1", "2"] { send(&writer, &topic, &sent(0, n)); }
    writer.commit_transaction(w).unwrap();
    let source = source(&brokers, &topic, Options::new());
    let mut rows = BTreeMap::new();
    let position = appended(&mut *follow(&source, None), &mut rows, 2);
    delete_records(&brokers, &topic, 0, 3);
    let feed = source.reader.feed().unwrap();
    let wanted = [Wanted { table: feed.table.clone(), fields: None }];
    let opened = feed.log.open(&wanted, Some(&position), &Run::new());
    assert!(opened.is_ok(), "nothing was lost, at {position:?}: {}", opened.err().unwrap());
}
```

## 13. A field that was not sent

**Where:** `nql-kafka/src/debezium.rs:172` (`fit`, `false => Insert(after)`), `:210` (`unavailable`)

`fit` drops `unchanged` where the row is not known, so the field is null; one run gives the error `not sent by the source`. And only a text equal to the placeholder is recognised: for a list Debezium sends `["__debezium_unavailable_value"]`, which is given as the row's value (the second line `k17` prints), and for bytes its base64 (read, not run).

**Fix:** Put the same error in the unchanged places when `fit` inserts. Recognise the placeholder in a list and as base64.

```rust
/// A row whose events a compaction has dropped but the last, which does not
/// send a field.
#[test]
fn k6_a_field_not_sent_of_a_row_not_known() {
    let Some(brokers) = brokers() else { return };
    let topic = create(&brokers, "r2-toast", 1);
    let e = event("null", "{\"id\":1,\"name\":\"__debezium_unavailable_value\"}", "u");
    produce(&brokers, &topic, [sent(0, &e)]);
    let s = session(&brokers, &topic, NAMES);
    let one = s.prepare("t.name").unwrap().run();
    let follow = followed(&s, "t.name");
    println!("one run {one:?}, followed {follow:?}");
    assert_eq!(one.is_ok(), follow.is_ok());
}
```

## 14. Encoded values inside arrays

**Where:** `nql-kafka/src/connect.rs:30` (`plain`)

A schema's `items` is not followed, so a `date[]` column gives `cannot cast 20454 to date`. Maps (`keys`, `values`) and `io.debezium.time.Time`/`MicroTime` are not decoded either (read, not run).

**Fix:** Follow `items` and `values` in `plain`.

```rust
/// A dimension's schema: an array of dates, a time, a toasted list.
#[test]
fn k17_encodings_inside_arrays() {
    let Some(brokers) = brokers() else { return };
    let topic = create(&brokers, "r2-array", 1);
    let date = "{\"type\":\"int32\",\"name\":\"io.debezium.time.Date\"}";
    let after = format!("{{\"type\":\"struct\",\"field\":\"after\",\"fields\":[{{\"field\":\"id\",\"type\":\"int32\"}},{{\"field\":\"days\",\"type\":\"array\",\"items\":{date}}}]}}");
    let message = format!("{{\"schema\":{{\"type\":\"struct\",\"fields\":[{after}]}},\"payload\":{{\"after\":{{\"id\":1,\"days\":[20454]}},\"op\":\"c\"}}}}");
    let toast = event("null", "{\"id\":1,\"days\":[\"__debezium_unavailable_value\"]}", "u");
    produce(&brokers, &topic, [sent(0, &message)]);
    let s = session(&brokers, &topic, &[("format", "debezium"), ("key", "id"), ("type", "struct(id: int, days: list(date))")]);
    let one = s.prepare("t.days").unwrap().run();
    println!("{one:?}");
    produce(&brokers, &topic, [sent(0, &toast)]);
    let s = session(&brokers, &topic, &[("format", "debezium"), ("key", "id"), ("type", "struct(id: int, days: list(text))")]);
    println!("{:?}", s.prepare("t.days").unwrap().run());
    assert!(one.is_ok());
}
```

## 15. `unique` and a new partition

**Where:** `nql/src/package/facts.rs:408`, `:418` (`advance`, what it forgets)

Ids are forgotten once a copy would be late in every partition there *is*. A partition made later has no watermark, so a copy there is kept; one run remembers all ids and drops it.

**Fix:** Start a partition that appears after the first commit at the watermark the source has reached, and say so in the guide. One run then has to do the same or the two differ; so this is a decision for the owner.

```rust
/// `unique` where a partition that nobody announced brings the copy.
#[test]
fn a_copy_in_a_partition_that_is_new() {
    let log = Script {
        parts: 1,
        commits: Arc::new(vec![
            (vec![(0, 1, 0)], true),
            (vec![(0, 2, 1000)], true),
            (vec![(0, 3, 2000)], true),
            (vec![(1, 1, 0)], true),
        ]),
    };
    let two = Script { parts: 2, ..log.clone() };
    let now = Arc::new(Mutex::new(0));
    let facts = [("lateness", "30s".into()), ("unique", "id".into())];
    let mut session = Session::new();
    session.bind("events", source(&two, &facts, &now));
    let one = session.prepare("count(events)").unwrap().run().unwrap();
    // Followed since before partition 1 was made.
    let feed = source(&log, &facts, &now).reader.feed().unwrap();
    let mut commits = feed.log.open(&wanted(), None, &Run::new()).unwrap();
    let mut got = vec![];
    for _ in 0..4 { got.extend(ids(&commits.next(Duration::ZERO).unwrap())); }
    assert_eq!(Value::Int(got.len() as i64), one, "{got:?}");
}
```

## 16. An open transaction in `nq-positions`

**Where:** `nql-kafka/src/progress.rs:19` (`SETTLE`, 90 s), `:56` (`transaction.timeout.ms`, 300 s), `:229` (`settle`)

All replicas keep their positions in one topic, and starting one waits until no transaction is open there. One killed between writing its positions and the commit holds its own open for 5 minutes: another replica failed after 90.6 s with `nq-positions: a transaction stays open`.

**Fix:** Wait only for one's own records: starting the producer has already ended this name's transactions, so read up to the last stable offset, and beyond it uncommitted, and fail only if a record of this name is there. Or keep a partition per name.

```rust
/// A replica killed inside a transaction, and another that starts.
#[test]
fn k16_another_replicas_open_transaction() {
    let Ok(brokers) = std::env::var("R2_BROKER") else { return };
    // Makes nq-positions.
    let sink = |name: &str| nql_kafka::package().keep(Options::at(&format!("kafka://{brokers}/{}", unique(name)))).unwrap();
    let s = Session::new();
    let shape = Shape { ty: s.parse_type("list(struct(id: int))").unwrap(), key: None, grows: false };
    sink("r2-one").begin(&shape).unwrap();
    // As a replica that dies between its positions and the commit.
    // `Sender` sets this timeout.
    let writer: rdkafka::producer::BaseProducer = rdkafka::ClientConfig::new().set("bootstrap.servers", &brokers)
        .set("transactional.id", unique("r2-dead")).set("transaction.timeout.ms", "300000").create().unwrap();
    writer.init_transactions(Duration::from_secs(30)).unwrap();
    writer.begin_transaction().unwrap();
    send(&writer, "nq-positions", &Sent { key: Some("dead"), ..sent(0, "{}") });
    writer.flush(Duration::from_secs(10)).unwrap();
    let started = std::time::Instant::now();
    let begun = sink("r2-two").begin(&shape);
    println!("{:?} after {:?}", begun.as_ref().err(), started.elapsed());
    begun.unwrap();
}
```

## 17. `late:` holds rows several times

**Where:** `nql/src/package/facts.rs:476` (`write_late`)

The file is appended to as rows are read, not when a commit is stored. One late row, `every: 5s`, and a query that names the source twice: 2 lines after `kill -9` and 4 after the second one; the counts on standard error are doubled as well. Two single runs add a line each. The guide says "appended to", not that rows repeat.

**Fix:** Fix 1 removes the doubling per mention. For the rest: write late rows when `stored` is called for their position, and only when followed; or give each line its partition and offset, so that a reader can drop copies.


## 18. A topic that gets a second partition

**Where:** `nql-kafka/src/feed.rs:40` (`grows: partitions == 1`)

`grows` is decided when the topic is opened, and `refresh` takes up new partitions afterwards. Once partition 1 has given a row, the next one of partition 0 ends the query: `a row comes before the last, though it only grows`. It is loud and not wrong, but a state then refuses to go on (`only added: true` and is `false`; read, not run).

**Fix:** Say in `refresh` what happened: `the topic has a second partition now: start again`. Or have rows of a topic never `grow` unless an option says there will be one partition.

```rust
/// A second partition while a query that needs growing rows runs.
#[test]
fn k4_a_partition_more() {
    let Some(brokers) = brokers() else { return };
    let topic = create(&brokers, "r2-more", 1);
    produce(&brokers, &topic, ["1", "2"].map(|v| sent(0, v)));
    let s = session(&brokers, &topic, &[("type", "int")]);
    let prepared = s.prepare("t[:4]").unwrap();
    let mut following = prepared.follow(Run::new()).unwrap();
    while !following.next(NOW).unwrap().caught_up {}
    add_partitions(&brokers, &topic, 2);
    produce(&brokers, &topic, [sent(1, "100")]);
    let started = std::time::Instant::now();
    while started.elapsed() < Duration::from_secs(5) { following.next(NOW).unwrap(); }
    produce(&brokers, &topic, [sent(0, "3")]);
    while started.elapsed() < Duration::from_secs(8) { following.next(NOW).expect("goes on"); }
    let one = prepared.run().unwrap();
    assert_eq!(following.value().unwrap().to_value(), one);
}
```

## 19. Smaller ones

- **Null ids are copies of each other** (`facts.rs:395`): with `unique: id`, the second row without an id is dropped. SQL's `unique` keeps both. A question for the owner.

```rust
#[test]
fn null_ids_are_not_copies() {
    let mut session = Session::new();
    let ty = session.parse_type("list(struct(id: int?, ts: timestamp))").unwrap();
    let r = |s| Value::Struct(vec![Value::Null, Value::Timestamp(time(s))]);
    let mut options = Options::new().with("unique", "id");
    let s = Facts::take(&mut options).unwrap().apply(Source::value(ty, Value::List(vec![r(1), r(2)]))).unwrap();
    session.bind("events", s);
    assert_eq!(session.prepare("count(events)").unwrap().run().unwrap(), Value::Int(2));
}
```

- **NaN, infinity and null are one record key** (`replica.rs`, `key_of`): a group by a float that has two of them fails with `two rows have the record key null`.

```rust
/// NaN and null are two groups, and one record key.
#[test]
fn k14_keys_that_json_writes_alike() {
    let Some(brokers) = brokers() else { return };
    let topic = create(&brokers, "r2-nan", 1);
    let sink = unique("r2-out");
    let s = session(&brokers, &topic, &[("type", "struct(k: text?)")]);
    produce(&brokers, &topic, ["{\"k\":null}", "{\"k\":\"nan\"}", "{\"k\":\"inf\"}"].map(|v| sent(0, v)));
    let query = "group(t.{k: k::float?}, by: {k}).{k, n: count(value)}";
    println!("{:?}", s.prepare(query).unwrap().run());
    run_view(&s, query, &format!("kafka://{brokers}/{sink}"), &topic).unwrap();
}
```

- **`sessions` takes a negative gap** (`std/sessions.rs:86`): `gap: "-5 minutes"` puts equal times in two sessions. `duration_of` is right for `add`; a gap should be refused as `truncate` refuses one.
- **A record's time cannot be the `event_time`**: `record: true` makes `time` optional, and an event time may not be, so "by arrival" (streaming.md 2.5) cannot be written.

## What held

- `one_run_a_followed_one_and_the_model…` and `a_restart_decides_alike` over 1 to 3 partitions, without `idle`.
- Filters by a moving bound, `sessions` and `windows` against the executor (`nql/tests/review_time.rs`): 60 queries, 20 seeds, 4 modes, 52,800 steps with a restart after each, bound and rows changing in one step, errors, nulls, NaN, ties, decimals against floats, sessions at exactly the gap and over descending input. No difference.
- `truncate`, `windows` and `weekday` against Python's `datetime`: 1,500 times from the year 1 to 9991, 15 lengths, before 1970, over leap days and ends of years. No difference.
- Kafka: random transactions of two writers, committed and aborted, over 1 to 4 partitions, by a consumer that sleeps and restarts anywhere (`k19`); a compacted topic (`k18`); records of 900 kB with a fetch of 1 kB (`k13`).

Not looked at: TLS and SASL, more than one broker, `from: latest` across a restart, a rebalance (no group is joined).

## The change tried for 1 and 2

```diff
diff --git a/rust/crates/nql/src/maintain/sources.rs b/rust/crates/nql/src/maintain/sources.rs
index d051076..5d44a4b 100644
--- a/rust/crates/nql/src/maintain/sources.rs
+++ b/rust/crates/nql/src/maintain/sources.rs
@@ -234,12 +234,13 @@ impl Sources {
     /// per reader.
     pub fn register(&mut self, name: &str, ty: &NqlType, reader: &Arc<dyn Reader>) -> SourceId {
         let feed = reader.feed();
-        let same = |state: &SourceState| match (&state.feed, &feed) {
-            (Some(a), Some(b)) => Arc::ptr_eq(&a.log, &b.log) && a.table == b.table,
-            _ => state
-                .readers
-                .iter()
-                .any(|other| address(other) == address(reader)),
+        let same = |state: &SourceState| {
+            let mut readers = state.readers.iter();
+            let one_log = match (&state.feed, &feed) {
+                (Some(a), Some(b)) => Arc::ptr_eq(&a.log, &b.log) && a.table == b.table,
+                _ => false,
+            };
+            one_log || readers.any(|other| address(other) == address(reader))
         };
         if let Some(index) = self.0.iter().position(same) {
             let readers = &mut self.0[index].readers;
diff --git a/rust/crates/nql/src/package/facts.rs b/rust/crates/nql/src/package/facts.rs
index d1cba35..9346707 100644
--- a/rust/crates/nql/src/package/facts.rs
+++ b/rust/crates/nql/src/package/facts.rs
@@ -405,8 +405,9 @@ impl Gate {
 
     /// The least of the partitions' watermarks, of those that count; None
     /// where one of them has no row yet.
-    fn least(&self, lateness: Duration) -> Option<Timestamp> {
-        let mut active = self.parts.keys().filter(|part| !self.idle.contains(part));
+    fn least(&self, lateness: Duration, caught_up: bool) -> Option<Timestamp> {
+        let counts = |part: &&i64| !caught_up || !self.idle.contains(part);
+        let mut active = self.parts.keys().filter(counts);
         let first = self.of_part(*active.next()?, lateness)?;
         active.try_fold(first, |least, &part| {
             Some(least.min(self.of_part(part, lateness)?))
@@ -415,14 +416,14 @@ impl Gate {
 
     /// Moves the source's watermark on, and forgets the ids of rows a copy of
     /// which would be late anyway.
-    fn advance(&mut self, rules: &Rules, now: Timestamp) {
+    fn advance(&mut self, rules: &Rules, now: Timestamp, caught_up: bool) {
         let Some(lateness) = rules.facts.lateness else {
             return;
         };
-        let least = self.least(lateness);
+        let least = self.least(lateness, caught_up);
         self.reached = self.reached.max(least);
         // With every partition quiet, the clock moves it, by whole seconds.
-        if !self.parts.is_empty() && self.parts.keys().all(|p| self.idle.contains(p)) {
+        if caught_up && !self.parts.is_empty() && self.parts.keys().all(|p| self.idle.contains(p)) {
             let by_clock = shifted(now, lateness, true);
             let by_clock = Timestamp {
                 nanos: 0,
@@ -642,7 +643,7 @@ impl Commits for TimedCommits {
                 }
             }
         }
-        self.gate.advance(&self.rules, now);
+        self.gate.advance(&self.rules, now, commit.caught_up);
         commit.position = commit.position.map(|at| stored(&self.gate, at));
         Ok(commit)
     }
```

## Appendix: what the tests share

`nql/tests/review_facts.rs`:

```rust
//! Review: suspicions about facts.
use std::sync::{Arc, Mutex};
use std::time::Duration;

use nql::change::{apply, Held, Key as Id};
use nql::package::prelude::*;
use nql::package::{Commit, Commits, Facts, Feed, Log, Names, TableChange, Wanted};
use nql::session::Session;
use nql::types::element::PrimitiveType;
use nql::types::time::Timestamp;

const START: i64 = 1_700_000_000;
fn time(at: i64) -> Timestamp {
    Timestamp { secs: START + at, nanos: 0 }
}
/// (partition, id, seconds)
type R = (i64, i64, i64);
fn row(r: &R) -> Value {
    Value::Struct(vec![Value::Int(r.1), Value::Timestamp(time(r.2))])
}
fn row_type() -> NqlType {
    let p = |n: &str| primitive(&PrimitiveType::new(n));
    NqlType::structure(vec![field("id", p("int")), field("ts", p("timestamp"))], false)
}

/// Commits as they are written: rows, and whether that was all.
#[derive(Clone)]
struct Script {
    commits: Arc<Vec<(Vec<R>, bool)>>,
    parts: i64,
}
struct Reading {
    log: Script,
    at: usize,
    told: bool,
}
impl Commits for Reading {
    fn next(&mut self, _: Duration) -> Result<Commit> {
        let mut changes = Vec::new();
        if !self.told {
            changes.extend((0..self.log.parts).map(|part| (0, TableChange::Append { part, rows: vec![] })));
            self.told = true;
        }
        let mut caught_up = true;
        if let Some((rows, all)) = self.log.commits.get(self.at) {
            for (n, r) in rows.iter().enumerate() {
                let id = Id::tuple(&[
                    Id::of_value(&Value::Int(r.0)),
                    Id::of_value(&Value::Int((self.at * 1000 + n) as i64)),
                ]);
                changes.push((0, TableChange::Append { part: r.0, rows: vec![(id, row(r))] }));
            }
            caught_up = *all;
            self.at += 1;
        }
        let ended = self.at >= self.log.commits.len();
        Ok(Commit { changes, position: Some(Value::Int(self.at as i64)), time: None, caught_up, ended })
    }
}
impl Log for Script {
    fn open(&self, _: &[Wanted], from: Option<&Value>, _: &Run) -> Result<Box<dyn Commits>> {
        let at = match from { Some(Value::Int(at)) => *at as usize, _ => 0 };
        Ok(Box::new(Reading { log: self.clone(), at, told: false }))
    }
    fn describe(&self) -> String { "script".into() }
}
impl Reader for Script {
    fn read(&self, _: &[nql::package::Key], _: &Request, _: &Run) -> Result<Batches> {
        let rows: Vec<R> = self.commits.iter().flat_map(|c| c.0.clone()).collect();
        let batches = (0..self.parts).map(move |part| {
            Ok(Batch::of_partition(part, rows.iter().filter(|r| r.0 == part).map(row).collect()))
        });
        Ok(Batches::new(batches.collect::<Vec<_>>().into_iter()))
    }
    fn feed(&self) -> Option<Feed> {
        Some(Feed { log: Arc::new(self.clone()), table: "events".into(), names: Names::Given, grows: self.parts == 1, appends: true })
    }
    fn arrives(&self) -> bool { true }
    fn describe(&self, _: &Request) -> String { "script".into() }
}

fn source(log: &Script, pairs: &[(&str, serde_json::Value)], now: &Arc<Mutex<i64>>) -> Source {
    let mut options = pairs.iter().fold(Options::new().with("event_time", "ts"), |o, (k, v)| o.with(k, v.clone()));
    let facts = Facts::take(&mut options).unwrap();
    let now = now.clone();
    facts
        .with_clock(Arc::new(move || time(*now.lock().unwrap())))
        .apply(Source::new(nql::package::list(row_type()), log.clone()))
        .unwrap()
}
fn wanted() -> [Wanted; 1] {
    [Wanted { table: "events".into(), fields: None }]
}
fn ids(commit: &Commit) -> Vec<i64> {
    let mut out = vec![];
    for (_, c) in &commit.changes {
        if let TableChange::Append { rows, .. } = c {
            for (_, r) in rows {
                if let Value::Struct(f) = r { if let Value::Int(i) = f[0] { out.push(i) } }
            }
        }
    }
    out
}



fn follow_value(session: &Session, query: &str) -> Value {
    let prepared = session.prepare(query).unwrap();
    let mut following = prepared.follow(Run::new()).unwrap();
    let mut value = Held::Value(Value::Null);
    loop {
        let moved = following.next(Duration::from_millis(5)).unwrap();
        assert!(moved.error.is_none(), "{:?}", moved.error);
        if let Some(change) = moved.change { value = apply(&value, &change).unwrap(); }
        if moved.ended { break value.to_value(); }
    }
}
```

`nql/tests/review_twice.rs`:

```rust
//! Review: a source whose reader makes its log anew for each `feed()`, as a
//! topic's, a log of changes' and any source with facts does, read twice by
//! one query.
#[path = "restarting/faults.rs"]
#[allow(dead_code)]
mod faults;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use faults::{Faults, Memory};
use nql::change::Key as Id;
use nql::package::prelude::*;
use nql::package::{Commit, Commits, Feed, Log, Names, Replicated, TableChange, Wanted};
use nql::session::{Keeping, Session};
use nql::types::element::PrimitiveType;

const ROWS: i64 = 40;

#[derive(Clone, Default)]
struct Numbers(Arc<AtomicU64>);
struct Reading { at: i64, slow: u64 }
impl Commits for Reading {
    fn next(&mut self, _: Duration) -> Result<Commit> {
        // Two consumers of one topic do not keep pace.
        std::thread::sleep(Duration::from_millis(1 + 2 * self.slow));
        let mut changes = vec![];
        if self.at < ROWS {
            self.at += 1;
            let row = (Id::of_value(&Value::Int(self.at)), Value::Int(self.at));
            changes.push((0, TableChange::Append { part: 0, rows: vec![row] }));
        }
        let done = self.at == ROWS;
        // Caught up with what is there, again and again.
        Ok(Commit { changes, position: Some(Value::Int(self.at)), time: None, caught_up: true, ended: done })
    }
}
impl Log for Numbers {
    fn open(&self, _: &[Wanted], from: Option<&Value>, _: &Run) -> Result<Box<dyn Commits>> {
        let at = match from { Some(Value::Int(at)) => *at, _ => 0 };
        Ok(Box::new(Reading { at, slow: self.0.fetch_add(1, Ordering::Relaxed) % 2 }))
    }
    fn describe(&self) -> String { "numbers".into() }
}
impl Reader for Numbers {
    fn read(&self, _: &[nql::package::Key], _: &Request, _: &Run) -> Result<Batches> {
        Ok(Batches::of_rows((1..=ROWS).map(Value::Int).collect()))
    }
    fn feed(&self) -> Option<Feed> {
        Some(Feed { log: Arc::new(self.clone()), table: "n".into(), names: Names::Given, grows: true, appends: true })
    }
    fn describe(&self, _: &Request) -> String { "numbers".into() }
}
```

`nql-kafka/tests/review_kafka.rs` (`NQL_TEST_KAFKA=host:port`; for `k15` and `k16` also `R2_BROKER`, a broker of their own in a container named `r2-kafka`):

```rust
//! Review: suspicions about topics.
#![allow(clippy::all)]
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
    let Value::List(rows) = value else { panic!("{value:?}") };
    rows.iter().map(|r| match r { Value::Int(n) => *n, o => panic!("{o:?}") }).collect()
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
        if let Some(e) = moved.error { return Err(e.to_string()); }
        match moved.change {
            Some(change) => { value = apply(&value, &change).unwrap(); quiet = 0; }
            None if moved.caught_up => quiet += 1,
            None => {}
        }
        if quiet > 4 { return Ok(value.to_value()); }
    }
}
fn event(before: &str, after: &str, op: &str) -> String {
    format!("{{\"before\":{before},\"after\":{after},\"op\":\"{op}\",\"ts_ms\":1}}")
}
const NAMES: &[(&str, &str)] = &[("format", "debezium"), ("key", "id"), ("type", "struct(id: int, name: text?)")];



fn delete_topic(brokers: &str, topic: &str) {
    let admin: rdkafka::admin::AdminClient<rdkafka::client::DefaultClientContext> =
        rdkafka::ClientConfig::new().set("bootstrap.servers", brokers).create().unwrap();
    futures_executor::block_on(admin.delete_topics(&[topic], &rdkafka::admin::AdminOptions::new())).unwrap();
}
fn create_named(brokers: &str, topic: &str, partitions: i32) {
    use rdkafka::admin::*;
    let admin: AdminClient<rdkafka::client::DefaultClientContext> =
        rdkafka::ClientConfig::new().set("bootstrap.servers", brokers).create().unwrap();
    let new = NewTopic::new(topic, partitions, TopicReplication::Fixed(1));
    for _ in 0..50 {
        let made = futures_executor::block_on(admin.create_topics([&new], &AdminOptions::new())).unwrap();
        if made[0].is_ok() { return }
        std::thread::sleep(Duration::from_millis(200));
    }
    panic!("not made");
}








fn state(dir: &std::path::Path) -> Box<dyn nql::package::StateStore> {
    struct File(std::path::PathBuf, BTreeMap<(String, Vec<u8>), Vec<u8>>);
    impl nql::package::StateStore for File {
        fn load(&mut self) -> nql::package::Result<Vec<nql::maintain::Stored>> {
            let mem = MEM.lock().unwrap();
            self.1 = mem.get(&self.0).cloned().unwrap_or_default();
            Ok(self.1.iter().map(|((n, k), v)| (n.clone(), k.clone(), v.clone())).collect())
        }
        fn commit(&mut self, changes: Vec<nql::maintain::Entry>) -> nql::package::Result<()> {
            for c in changes {
                match c.value { Some(v) => { self.1.insert((c.node, c.key), v); } None => { self.1.remove(&(c.node, c.key)); } }
            }
            MEM.lock().unwrap().insert(self.0.clone(), self.1.clone());
            Ok(())
        }
    }
    type Entries = BTreeMap<(String, Vec<u8>), Vec<u8>>;
    static MEM: std::sync::Mutex<BTreeMap<std::path::PathBuf, Entries>> = std::sync::Mutex::new(BTreeMap::new());
    Box::new(File(dir.to_path_buf(), BTreeMap::new()))
}

/// One run of a view kept with a state, until `quiet` steps bring nothing.
fn run_view(s: &Session, query: &str, sink: &str, name: &str) -> std::result::Result<(), String> {
    let prepared = s.prepare(query).unwrap();
    let mut keeping = nql::session::Keeping::new(nql_kafka::package().keep(Options::at(sink)).unwrap());
    keeping.state = Some(state(std::path::Path::new(name)));
    let mut kept = prepared.keep(Run::new(), keeping).map_err(|e| e.to_string())?;
    let mut quiet = 0;
    while quiet < 5 {
        let moved = kept.next(NOW).map_err(|e| e.to_string())?;
        if let Some(e) = moved.error { return Err(e.to_string()) }
        quiet = if moved.change.is_none() && moved.caught_up { quiet + 1 } else { 0 };
    }
    kept.finish().map_err(|e| e.to_string())?;
    Ok(())
}






fn docker(args: &[&str]) {
    assert!(std::process::Command::new("docker").args(args).stdout(std::process::Stdio::null()).status().unwrap().success());
}






type Kept = std::sync::Arc<std::sync::Mutex<(Option<Held>, Option<Value>)>>;
struct Place(Kept);
impl Replica for Place {
    fn begin(&mut self, _: &Shape) -> nql::package::Result<Option<Positions>> { Ok(self.0.lock().unwrap().1.clone()) }
    fn reset(&mut self, value: &Held, at: &Positions) -> nql::package::Result<()> { *self.0.lock().unwrap() = (Some(value.clone()), Some(at.clone())); Ok(()) }
    fn apply(&mut self, change: Option<&nql::change::Change>, at: &Positions) -> nql::package::Result<()> {
        let mut kept = self.0.lock().unwrap();
        if let Some(change) = change { kept.0 = Some(apply(kept.0.as_ref().unwrap(), change).unwrap()) }
        kept.1 = Some(at.clone());
        Ok(())
    }
    fn finish(&mut self) -> nql::package::Result<Written> { Ok(Written { rows: 0, to: None }) }
}
```
