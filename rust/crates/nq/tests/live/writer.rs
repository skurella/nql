//! What changes: orders are placed, updated, moved and deleted, customers
//! renamed, clicks sent, some late and some twice.

use std::collections::{BTreeMap, VecDeque};
use std::time::Duration;

use postgres::{Client, NoTls};
use rdkafka::producer::{BaseProducer, BaseRecord, Producer};
use rdkafka::ClientConfig;

use crate::setup::Demo;

const CUSTOMERS: u64 = 12;
/// The order of customer 0, whose total counts the commits; no other change
/// touches either.
pub const PROBE: i32 = 100_000;

pub struct Rng(pub u64);

impl Rng {
    pub fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

/// `millis` after the midnight a day's clicks start from.
fn time(millis: u64) -> String {
    let (seconds, millis) = (millis / 1_000, millis % 1_000);
    let (hours, minutes, seconds) = (seconds / 3_600, seconds / 60 % 60, seconds % 60);
    format!("2026-01-01T{hours:02}:{minutes:02}:{seconds:02}.{millis:03}Z")
}

pub struct Writer {
    client: Client,
    producer: BaseProducer,
    topic: String,
    commits: i32,
    orders: u64,
    live: Vec<i32>,
    /// What was done, by name.
    counts: BTreeMap<&'static str, u64>,
    /// The clicks of each user, each counted once.
    pub clicked: BTreeMap<u64, u64>,
    click: u64,
    recent: VecDeque<(String, String)>,
}

impl Writer {
    pub fn new(demo: &Demo) -> Writer {
        let producer = ClientConfig::new()
            .set("bootstrap.servers", &demo.broker)
            .create()
            .expect("a producer");
        Writer {
            client: Client::connect(&demo.url, NoTls).expect("the database"),
            producer,
            topic: demo.clicks.clone(),
            commits: 0,
            orders: 0,
            live: Vec::new(),
            counts: BTreeMap::new(),
            clicked: BTreeMap::new(),
            click: 0,
            recent: VecDeque::new(),
        }
    }

    /// The data there is before anything runs.
    pub fn fill(&mut self, rng: &mut Rng) {
        let mut sql = String::from("INSERT INTO customers VALUES (0, 'Probe');");
        sql += &format!("INSERT INTO orders VALUES ({PROBE}, 0, {PROBE}, 'open');");
        for id in 1..=CUSTOMERS {
            sql += &format!("INSERT INTO customers VALUES ({id}, 'customer {id}');");
        }
        for _ in 0..3 * CUSTOMERS {
            sql += &self.place(rng);
        }
        self.client.batch_execute(&sql).expect("filled");
    }

    fn count(&mut self, what: &'static str) {
        *self.counts.entry(what).or_default() += 1;
    }

    fn place(&mut self, rng: &mut Rng) -> String {
        self.orders += 1;
        let id = self.orders as i32;
        self.live.push(id);
        let (customer, total) = (1 + rng.below(CUSTOMERS), rng.below(450));
        format!("INSERT INTO orders VALUES ({id}, {customer}, {total}, 'new');")
    }

    /// One transaction of a few changes; gives its number.
    pub fn commit(&mut self, rng: &mut Rng) -> i32 {
        let mut sql = String::new();
        for _ in 0..1 + rng.below(3) {
            let at = rng.below(self.live.len().max(1) as u64) as usize;
            let customer = 1 + rng.below(CUSTOMERS);
            let what = rng.below(10);
            let Some(&order) = self.live.get(at) else {
                sql += &self.place(rng);
                continue;
            };
            sql += &match what {
                0 | 1 => {
                    self.count("placed");
                    self.place(rng)
                }
                2..=4 => {
                    self.count("updated");
                    let total = rng.below(450);
                    format!(
                        "UPDATE orders SET total = {total}, status = 'paid' WHERE id = {order};"
                    )
                }
                5 | 6 => {
                    self.count("moved");
                    format!("UPDATE orders SET customer_id = {customer} WHERE id = {order};")
                }
                7 | 8 => {
                    self.count("deleted");
                    self.live.swap_remove(at);
                    format!("DELETE FROM orders WHERE id = {order};")
                }
                _ => {
                    self.count("renames");
                    let name = format!("customer {customer} v{}", self.commits);
                    format!("UPDATE customers SET name = '{name}' WHERE id = {customer};")
                }
            };
        }
        self.commits += 1;
        let total = PROBE + self.commits;
        sql += &format!("UPDATE orders SET total = {total} WHERE id = {PROBE};");
        // One transaction: the simple protocol runs the statements as one.
        self.client.batch_execute(&sql).expect("committed");
        self.commits
    }

    /// A click or two: one now and then late, or sent before.
    pub fn clicks(&mut self, rng: &mut Rng) {
        for _ in 0..rng.below(3) {
            let (key, record) = match rng.below(8) {
                0 if !self.recent.is_empty() => {
                    self.count("twice");
                    self.recent[rng.below(self.recent.len() as u64) as usize].clone()
                }
                random => {
                    self.click += 1;
                    let id = self.click;
                    let user = 1 + rng.below(CUSTOMERS);
                    // A second of event time each; a late one twenty behind.
                    let mut at = 1_000 * (3_600 + id);
                    if random == 1 {
                        self.count("late");
                        at -= 19_500;
                    }
                    let page = ["/", "/cart", "/shoes", "/pay", "/help"][rng.below(5) as usize];
                    let record = format!(
                        "{{\"id\":{id},\"user\":{user},\"page\":\"{page}\",\"at\":\"{}\"}}",
                        time(at)
                    );
                    *self.clicked.entry(user).or_default() += 1;
                    self.count("clicks");
                    let sent = (user.to_string(), record);
                    self.recent.push_back(sent.clone());
                    if self.recent.len() > 20 {
                        self.recent.pop_front();
                    }
                    sent
                }
            };
            let out = BaseRecord::to(&self.topic).key(&key).payload(&record);
            self.producer.send(out).map_err(|(e, _)| e).expect("sent");
        }
        self.producer
            .flush(Duration::from_secs(10))
            .expect("flushed");
    }

    /// What has been done so far.
    pub fn done(&self) -> String {
        let count = |what| self.counts.get(what).copied().unwrap_or(0);
        format!(
            "{} commits: orders {} placed, {} updated, {} moved, {} deleted, {} renames; \
             {} clicks, {} late, {} sent twice",
            self.commits,
            count("placed"),
            count("updated"),
            count("moved"),
            count("deleted"),
            count("renames"),
            count("clicks"),
            count("late"),
            count("twice"),
        )
    }
}
