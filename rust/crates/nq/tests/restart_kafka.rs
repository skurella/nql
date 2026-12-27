//! `nq run` over a Kafka topic with event time and `unique`, killed with
//! SIGKILL at random moments while records come: into a topic of rows, an
//! upsert topic and an SQLite table. Runs where `NQL_TEST_KAFKA` names a
//! broker.

mod guard;

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{ChildStderr, Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use rdkafka::consumer::{BaseConsumer, Consumer};
use rdkafka::message::Message;
use rdkafka::producer::{BaseProducer, BaseRecord, Producer};
use rdkafka::{ClientConfig, Offset, TopicPartitionList};

use guard::Guarded;

const NQ: &str = env!("CARGO_BIN_EXE_nq");

const ROWS: &str = "orders[total > 20].{id, total}";
const TOTALS: &str =
    "group(orders, by: {customer}).{customer, n: count(value), total: sum(value.total)}";

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

/// The topics of one run, and what was produced.
struct Input {
    broker: String,
    name: String,
    producer: BaseProducer,
    sent: Vec<String>,
    next: u64,
}

impl Input {
    fn new(broker: String) -> Input {
        let producer = ClientConfig::new()
            .set("bootstrap.servers", &broker)
            .create()
            .expect("a producer");
        Input {
            broker,
            name: format!("nq_restart_{}", std::process::id()),
            producer,
            sent: Vec::new(),
            next: 0,
        }
    }

    fn topic(&self, name: &str) -> String {
        format!("{}_{name}", self.name)
    }

    /// A few records: now and then one that came before, or long after its
    /// time.
    fn grow(&mut self, rng: &mut Rng) {
        let topic = self.topic("in");
        for _ in 0..rng.below(20) {
            self.next += 1;
            let next = self.next;
            let (customer, total) = (rng.below(8), rng.below(50));
            let late = if rng.below(10) == 0 { 100 } else { 0 };
            let second = next - next.min(late);
            let (minute, second) = (second / 60 % 60, second % 60);
            let record = match rng.below(8) {
                0 if !self.sent.is_empty() => {
                    self.sent[rng.below(self.sent.len() as u64) as usize].clone()
                }
                _ => format!(
                    "{{\"id\":{next},\"customer\":{customer},\"total\":{total},\
                     \"at\":\"2026-01-01T00:{minute:02}:{second:02}Z\"}}"
                ),
            };
            let out: BaseRecord<'_, (), str> = BaseRecord::to(&topic).payload(&record);
            self.producer.send(out).map_err(|(e, _)| e).expect("sent");
            self.sent.push(record);
        }
        self.producer
            .flush(Duration::from_secs(30))
            .expect("flushed");
    }

    /// The key and value of every committed record of a topic.
    fn records(&self, name: &str) -> Vec<(Option<String>, Option<String>)> {
        let topic = self.topic(name);
        let consumer: BaseConsumer = ClientConfig::new()
            .set("bootstrap.servers", &self.broker)
            .set("group.id", "nq-restart-test")
            .set("isolation.level", "read_committed")
            .create()
            .expect("a consumer");
        let mut list = TopicPartitionList::new();
        list.add_partition_offset(&topic, 0, Offset::Beginning)
            .expect("a partition");
        consumer.assign(&list).expect("assigned");
        let text = |bytes: Option<&[u8]>| bytes.map(|b| String::from_utf8_lossy(b).into_owned());
        let mut records = Vec::new();
        let mut heard = Instant::now();
        while heard.elapsed() < Duration::from_secs(3) {
            if let Some(record) = consumer.poll(Duration::from_millis(100)) {
                let record = record.expect("a record");
                records.push((text(record.key()), text(record.payload())));
                heard = Instant::now();
            }
        }
        records
    }
}

fn directory() -> PathBuf {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("restart_kafka");
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).expect("a directory");
    path
}

fn configure(directory: &Path, input: &Input) {
    let at = format!("kafka://{}", input.broker);
    let [source, rows, totals] = ["in", "rows", "totals"].map(|t| input.topic(t));
    let text = format!(
        "sources:
  orders: {{package: kafka, location: \"{at}/{source}\", type: \"struct(id: int, customer: int, total: int, at: timestamp)\", event_time: at, lateness: 5s, unique: id}}
state: .nq/state
views:
  rows: {{query: '{ROWS}', to: \"{at}/{rows}\"}}
  totals: {{query: '{TOTALS}', to: \"{at}/{totals}\"}}
  table: {{query: '{TOTALS}', to: \"sqlite:views.db?table=totals\"}}
"
    );
    fs::write(directory.join("nq.yaml"), text).expect("nq.yaml");
}

fn lines_of(stderr: ChildStderr) -> Receiver<String> {
    let (send, receive) = channel();
    thread::spawn(move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            if send.send(line).is_err() {
                return;
            }
        }
    });
    receive
}

/// The rows a query gives, sorted, as JSON.
fn rows(directory: &Path, args: &[&str]) -> Vec<String> {
    let output = Command::new(NQ)
        .args(args)
        .current_dir(directory)
        .stdin(Stdio::null())
        .output()
        .expect("nq runs");
    let said = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{args:?}: {said}");
    let out = String::from_utf8(output.stdout).expect("text");
    sorted(out.lines())
}

/// Lines of JSON objects, written one way and sorted.
fn sorted<'l>(lines: impl Iterator<Item = &'l str>) -> Vec<String> {
    let mut rows: Vec<String> = lines
        .map(|line| {
            let mut row: serde_json::Value = serde_json::from_str(line).expect("a row");
            let object = row.as_object_mut().expect("a struct");
            object.remove("nq_id");
            let mut fields: Vec<(&String, &serde_json::Value)> = object.iter().collect();
            fields.sort_by_key(|(name, _)| *name);
            format!("{fields:?}")
        })
        .collect();
    rows.sort();
    rows
}

#[test]
fn killed_over_a_topic() {
    let Ok(broker) = std::env::var("NQL_TEST_KAFKA") else {
        println!("skipped: NQL_TEST_KAFKA is not set");
        return;
    };
    let directory = directory();
    let mut input = Input::new(broker);
    let mut rng = Rng(5);
    // So that the topic is there.
    while input.sent.is_empty() {
        input.grow(&mut rng);
    }
    configure(&directory, &input);

    for round in 0..15 {
        let mut child = Command::new(NQ)
            .args(["run"])
            .current_dir(&directory)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("nq starts")
            .guarded();
        let said = lines_of(child.stderr.take().expect("piped"));
        let up = if round == 0 { 3 } else { rng.below(4) };
        let mut heard = 0;
        while heard < up {
            match said.recv_timeout(Duration::from_secs(120)) {
                Ok(line) if line.ends_with("up to date") => heard += 1,
                Ok(line) if line.contains("set aside") => {}
                Ok(line) => {
                    thread::sleep(Duration::from_secs(2));
                    let rest: Vec<String> = said.try_iter().collect();
                    panic!("nq said: {line}, then {rest:?}")
                }
                Err(error) => panic!("after {heard} views: {error}"),
            }
        }
        for _ in 0..rng.below(6) {
            thread::sleep(Duration::from_millis(rng.below(100)));
            input.grow(&mut rng);
        }
        thread::sleep(Duration::from_millis(rng.below(200)));
        if let Some(status) = child.try_wait().expect("a child") {
            let said: Vec<String> = said.iter().collect();
            panic!("nq ended on its own, {status}: {said:?}");
        }
        child.kill().expect("killed");
        child.wait().expect("ended");
        input.grow(&mut rng);
    }

    let output = Command::new(NQ)
        .args(["run", "--once"])
        .current_dir(&directory)
        .output()
        .expect("nq runs");
    let said = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "the last run: {said}");

    let expected = rows(&directory, &[ROWS, "-t", "ndjson"]);
    let written = input.records("rows");
    let written = written.iter().filter_map(|(_, value)| value.as_deref());
    assert_eq!(sorted(written), expected, "the topic of rows");

    let expected = rows(&directory, &[TOTALS, "-t", "ndjson"]);
    let mut latest = BTreeMap::new();
    for (key, value) in input.records("totals") {
        match value {
            Some(value) => latest.insert(key, value),
            None => latest.remove(&key),
        };
    }
    let held = sorted(latest.values().map(String::as_str));
    assert_eq!(held, expected, "the upsert topic");

    let table = rows(&directory, &["it.totals.{*}", "views.db", "-t", "ndjson"]);
    assert_eq!(table, expected, "the table");

    input.grow(&mut rng);
    let output = Command::new(NQ)
        .args(["status", "table"])
        .current_dir(&directory)
        .output()
        .expect("nq runs");
    let said = String::from_utf8_lossy(&output.stdout);
    assert!(said.contains(" records behind"), "{said}");
}
