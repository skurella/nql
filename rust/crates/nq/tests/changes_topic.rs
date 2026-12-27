//! A result sent through a topic of changes to a second `nq`: the writer and
//! the reader are both killed and started again, and the writer starts over
//! once, and the reader ends with what the writer's query gives. Runs where
//! `NQL_TEST_KAFKA` names a broker.

mod guard;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use rdkafka::admin::{AdminClient, AdminOptions};
use rdkafka::client::DefaultClientContext;
use rdkafka::producer::{BaseProducer, BaseRecord, Producer};
use rdkafka::{ClientConfig, Offset, TopicPartitionList};

use guard::{Guard, Guarded};

const NQ: &str = env!("CARGO_BIN_EXE_nq");

const TOTALS: &str =
    "group(orders, by: {customer}).{customer, n: count(value), total: sum(value.total)}";

fn nq(directory: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(NQ);
    command
        .args(args)
        .current_dir(directory)
        .stdin(Stdio::null());
    command
}

/// What an `nq` that ends by itself printed: its rows, sorted.
fn rows(directory: &Path, args: &[&str]) -> Result<Vec<String>, String> {
    let output = nq(directory, args).output().expect("nq runs");
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned());
    }
    let out = String::from_utf8(output.stdout).expect("text");
    let mut rows: Vec<String> = out.lines().map(str::to_owned).collect();
    rows.sort();
    Ok(rows)
}

fn start(directory: &Path) -> Guard {
    let log = fs::File::create(directory.join("log")).expect("a log");
    nq(directory, &["run"])
        .stdout(Stdio::null())
        .stderr(log)
        .spawn()
        .expect("nq starts")
        .guarded()
}

fn kill(directory: &Path, child: &mut Guard) {
    let ended = child.try_wait().expect("a child");
    let said = fs::read_to_string(directory.join("log")).unwrap_or_default();
    assert!(ended.is_none(), "nq ended on its own: {said}");
    child.kill().expect("killed");
    child.wait().expect("ended");
}

struct Setup {
    broker: String,
    name: String,
    writer: PathBuf,
    reader: PathBuf,
}

impl Setup {
    /// The writer's config, sending as the replica `name`.
    fn configure(&self, replica: &str) {
        let Setup { broker, name, .. } = self;
        let at = format!("kafka://{broker}");
        fs::write(
            self.writer.join("nq.yaml"),
            format!(
                "sources:
  orders: {{package: kafka, location: \"{at}/{name}_in\", type: \"struct(id: int, customer: int, total: int)\"}}
state: .nq/state
views:
  totals: {{query: '{TOTALS}', to: {{package: kafka, location: \"{at}/{name}_out\", format: changes, name: {replica}}}}}
"
            ),
        )
        .expect("nq.yaml");
        fs::write(
            self.reader.join("nq.yaml"),
            format!(
                "sources:
  totals: {{package: kafka, location: \"{at}/{name}_out\", format: changes}}
state: .nq/state
views:
  copy: {{query: 'totals', to: \"sqlite:views.db?table=copy\"}}
"
            ),
        )
        .expect("nq.yaml");
    }

    /// Waits until the reader's table holds what the writer's query gives.
    fn same(&self, when: &str) {
        let until = Instant::now() + Duration::from_secs(30);
        loop {
            let want = rows(&self.writer, &[TOTALS, "-t", "ndjson"]).expect("the query");
            let got = rows(
                &self.reader,
                &["it.copy.{customer, n, total}", "views.db", "-t", "ndjson"],
            );
            if got.as_ref() == Ok(&want) {
                return;
            }
            let said = fs::read_to_string(self.reader.join("log")).unwrap_or_default();
            assert!(
                Instant::now() < until,
                "{when}: {got:?} is not {want:?}: {said}"
            );
            thread::sleep(Duration::from_millis(100));
        }
    }
}

#[test]
fn a_result_followed_through_a_topic_of_changes() {
    let Ok(broker) = std::env::var("NQL_TEST_KAFKA") else {
        println!("skipped: NQL_TEST_KAFKA is not set");
        return;
    };
    let base = Path::new(env!("CARGO_TARGET_TMPDIR")).join("changes_topic");
    let _ = fs::remove_dir_all(&base);
    let setup = Setup {
        name: format!("nq_changes_{}", std::process::id()),
        writer: base.join("writer"),
        reader: base.join("reader"),
        broker,
    };
    fs::create_dir_all(&setup.writer).expect("a directory");
    fs::create_dir_all(&setup.reader).expect("a directory");

    let producer: BaseProducer = ClientConfig::new()
        .set("bootstrap.servers", &setup.broker)
        .create()
        .expect("a producer");
    let topic = format!("{}_in", setup.name);
    let mut next = 0u64;
    let mut grow = |count: u64| {
        for _ in 0..count {
            next += 1;
            let record = format!(
                "{{\"id\":{next},\"customer\":{},\"total\":{}}}",
                next % 7,
                next % 40
            );
            let out: BaseRecord<'_, (), str> = BaseRecord::to(&topic).payload(&record);
            producer.send(out).map_err(|(e, _)| e).expect("sent");
        }
        producer.flush(Duration::from_secs(30)).expect("flushed");
    };
    grow(20);
    let replica = format!("{}_first", setup.name);
    setup.configure(&replica);

    // The reader starts first: it waits for the topic, and a single run fails.
    let single = rows(&setup.reader, &["totals", "-t", "ndjson"]).expect_err("nothing yet");
    assert!(
        single.contains("no stream of changes there yet"),
        "{single}"
    );
    let mut reader = start(&setup.reader);
    let until = Instant::now() + Duration::from_secs(30);
    loop {
        let said = fs::read_to_string(setup.reader.join("log")).unwrap_or_default();
        if said.contains("copy: waiting: ") {
            break;
        }
        assert!(Instant::now() < until, "not waiting: {said}");
        thread::sleep(Duration::from_millis(50));
    }
    let mut writer = start(&setup.writer);
    setup.same("at the start");

    for round in 0..6 {
        grow(5);
        match round % 3 {
            0 => {
                kill(&setup.writer, &mut writer);
                grow(5);
                writer = start(&setup.writer);
            }
            1 => {
                kill(&setup.reader, &mut reader);
                grow(5);
                reader = start(&setup.reader);
            }
            _ => {
                kill(&setup.writer, &mut writer);
                kill(&setup.reader, &mut reader);
                grow(5);
                writer = start(&setup.writer);
                reader = start(&setup.reader);
            }
        }
        setup.same(&format!("after round {round}"));
    }

    // The writer loses its state: it sends the whole value again.
    kill(&setup.writer, &mut writer);
    fs::remove_dir_all(setup.writer.join(".nq")).expect("removed");
    grow(3);
    writer = start(&setup.writer);
    setup.same("after the writer lost its state");

    // Its positions too: a new header, and messages numbered from 0.
    kill(&setup.writer, &mut writer);
    kill(&setup.reader, &mut reader);
    fs::remove_dir_all(setup.writer.join(".nq")).expect("removed");
    setup.configure(&format!("{}_second", setup.name));
    grow(3);
    writer = start(&setup.writer);
    reader = start(&setup.reader);
    setup.same("after a new header");
    fs::remove_dir_all(setup.reader.join(".nq")).expect("removed");
    kill(&setup.reader, &mut reader);
    reader = start(&setup.reader);
    setup.same("after the reader started over");

    kill(&setup.writer, &mut writer);
    kill(&setup.reader, &mut reader);

    // A topic that no longer starts where it did is refused.
    delete_first(&setup.broker, &format!("{}_out", setup.name));
    let refused = rows(&setup.reader, &["totals", "-t", "ndjson"]).expect_err("refused");
    assert!(refused.contains("has been deleted"), "{refused}");
}

/// Deletes the first record of the topic.
fn delete_first(broker: &str, topic: &str) {
    let admin: AdminClient<DefaultClientContext> = ClientConfig::new()
        .set("bootstrap.servers", broker)
        .create()
        .expect("an admin client");
    let mut list = TopicPartitionList::new();
    list.add_partition_offset(topic, 0, Offset::Offset(1))
        .expect("a partition");
    let options = AdminOptions::new();
    let deleted = futures_executor::block_on(admin.delete_records(&list, &options));
    deleted.expect("deleted");
}
