//! `nq run` over a Postgres database with a permanent slot, killed with SIGKILL
//! at random moments while transactions commit: into a table of the database
//! and into a change log. Runs where `NQL_TEST_POSTGRES` names a server.

mod guard;

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{ChildStderr, Command, Output, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::thread;
use std::time::Duration;

use postgres::{Client, NoTls};

use guard::{Guard, Guarded};

const NQ: &str = env!("CARGO_BIN_EXE_nq");

const KEPT: &str = "shop.orders[total > 20].{id, total}";
const GROUPED: &str =
    "group(shop.orders, by: {customer}).{customer, n: count(value), total: sum(value.total)}";

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

/// A database of one test's own; it and its slots go when dropped.
struct Database {
    server: String,
    name: String,
    url: String,
    /// What the names of its slots start with.
    slots: String,
}

impl Database {
    fn new(test: &str) -> Option<Database> {
        let Ok(server) = std::env::var("NQL_TEST_POSTGRES") else {
            println!("skipped {test}: NQL_TEST_POSTGRES is not set");
            return None;
        };
        let name = format!("nql_restart_{test}_{}", std::process::id());
        let mut client = Client::connect(&server, NoTls).expect("the server");
        client
            .batch_execute(&format!("DROP DATABASE IF EXISTS {name} WITH (FORCE)"))
            .expect("no database");
        client
            .batch_execute(&format!("CREATE DATABASE {name} TEMPLATE template0"))
            .expect("a database");
        let (base, _) = server.rsplit_once('/').expect("a url with a database");
        let url = format!("{base}/{name}");
        let slots = format!("nq_{test}_{}", std::process::id());
        let database = Database {
            server,
            name,
            url,
            slots,
        };
        database.execute(
            "CREATE TABLE orders (id int PRIMARY KEY, customer int NOT NULL, total int NOT NULL)",
        );
        Some(database)
    }

    fn execute(&self, sql: &str) {
        let mut client = Client::connect(&self.url, NoTls).expect("the database");
        client.batch_execute(sql).expect(sql);
    }
}

impl Drop for Database {
    fn drop(&mut self) {
        let Ok(mut client) = Client::connect(&self.url, NoTls) else {
            return;
        };
        let sql = format!(
            "SELECT pg_drop_replication_slot(slot_name) FROM pg_replication_slots \
             WHERE database = '{}'",
            self.name
        );
        for _ in 0..50 {
            if client.batch_execute(&sql).is_ok() {
                break;
            }
            thread::sleep(Duration::from_millis(100));
        }
        drop(client);
        if let Ok(mut client) = Client::connect(&self.server, NoTls) {
            let drop = format!("DROP DATABASE IF EXISTS {} WITH (FORCE)", self.name);
            let _ = client.batch_execute(&drop);
        }
    }
}

fn directory(name: &str) -> PathBuf {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("restart_postgres")
        .join(name);
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).expect("a directory");
    path
}

/// One source for all the views, with a slot or without; each view has its
/// own slot, named from the source and the view.
fn configure(directory: &Path, database: &Database, slot: bool, every: &str) {
    let url = &database.url;
    let slot = match slot {
        true => format!(", slot: {}", database.slots),
        false => String::new(),
    };
    let text = format!(
        "sources:
  shop: {{package: postgres, location: \"{url}\"{slot}}}
state: .nq/state
views:
  kept: {{query: '{KEPT}', to: \"{url}?table=kept\"}}
  grouped: {{query: '{GROUPED}', to: grouped.changes{every}}}
"
    );
    fs::write(directory.join("nq.yaml"), text).expect("nq.yaml");
}

impl Database {
    fn slot_names(&self) -> Vec<String> {
        let mut client = Client::connect(&self.url, NoTls).expect("the database");
        let found = client
            .query(
                "SELECT slot_name::text FROM pg_replication_slots \
                 WHERE database = current_database() ORDER BY 1",
                &[],
            )
            .expect("the slots");
        found.iter().map(|row| row.get(0)).collect()
    }
}

/// A few transactions.
fn change(database: &Database, rng: &mut Rng, next: &mut u64) {
    for _ in 0..rng.below(5) {
        *next += 1;
        let (customer, total) = (rng.below(6), rng.below(50));
        let old = rng.below(*next);
        database.execute(&match rng.below(5) {
            0 => format!("DELETE FROM orders WHERE id = {old}"),
            1 => {
                format!("UPDATE orders SET total = {total}, customer = {customer} WHERE id = {old}")
            }
            _ => format!("INSERT INTO orders VALUES ({next}, {customer}, {total})"),
        });
    }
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

fn start(directory: &Path) -> (Guard, Receiver<String>) {
    let mut child = Command::new(NQ)
        .args(["run"])
        .current_dir(directory)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("nq starts")
        .guarded();
    let said = lines_of(child.stderr.take().expect("piped"));
    (child, said)
}

/// Waits until `count` views have said they are up to date.
fn up_to_date(said: &Receiver<String>, count: u64) {
    let mut heard = Vec::new();
    while (heard.len() as u64) < count {
        match said.recv_timeout(Duration::from_secs(30)) {
            Ok(line) if line.ends_with("up to date") => heard.push(line),
            Ok(line) => panic!("nq said: {line}"),
            Err(error) => panic!("after {heard:?}: {error}"),
        }
    }
}

fn nq(directory: &Path, args: &[&str]) -> Output {
    let output = Command::new(NQ)
        .args(args)
        .current_dir(directory)
        .stdin(Stdio::null())
        .output()
        .expect("nq runs");
    let said = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{args:?}: {said}");
    output
}

/// The rows a query gives, without the column a kept table adds, sorted.
fn rows(directory: &Path, args: &[&str]) -> Vec<String> {
    let out = String::from_utf8(nq(directory, args).stdout).expect("text");
    let mut rows: Vec<String> = out
        .lines()
        .map(|line| {
            let mut row: serde_json::Value = serde_json::from_str(line).expect("a row");
            row.as_object_mut().expect("a struct").remove("nq_id");
            row.to_string()
        })
        .collect();
    rows.sort();
    rows
}

fn check(directory: &Path, database: &Database) {
    nq(directory, &["run", "--once"]);
    let source = format!("shop={}", database.url);
    let run = rows(directory, &[KEPT, &source, "-t", "ndjson"]);
    let kept = rows(directory, &["it.kept.{*}", &database.url, "-t", "ndjson"]);
    assert_eq!(kept, run, "the table");

    let run = rows(directory, &[GROUPED, &source, "-t", "ndjson"]);
    let log = rows(directory, &["it", "grouped.changes", "-t", "ndjson"]);
    assert_eq!(log, run, "the change log");
}

#[test]
fn killed_over_a_slot() {
    let Some(database) = Database::new("killed") else {
        return;
    };
    let directory = directory("killed");
    configure(&directory, &database, true, "");
    let mut rng = Rng(7);
    let mut next = 0;
    change(&database, &mut rng, &mut next);

    for round in 0..25 {
        let (mut child, said) = start(&directory);
        // The first is left to make its slots; later ones die at any time.
        let up = if round == 0 { 2 } else { rng.below(3) };
        up_to_date(&said, up);
        for _ in 0..rng.below(6) {
            thread::sleep(Duration::from_millis(rng.below(30)));
            change(&database, &mut rng, &mut next);
        }
        thread::sleep(Duration::from_millis(rng.below(30)));
        if let Some(status) = child.try_wait().expect("a child") {
            let said: Vec<String> = said.iter().collect();
            panic!("nq ended on its own, {status}: {said:?}");
        }
        child.kill().expect("killed");
        child.wait().expect("ended");
        change(&database, &mut rng, &mut next);
    }
    check(&directory, &database);
    let status = nq(&directory, &["status"]);
    let said = String::from_utf8_lossy(&status.stdout);
    assert!(said.contains("bytes of the server's WAL behind"), "{said}");
    let slots = &database.slots;
    let expected = [format!("{slots}_grouped"), format!("{slots}_kept")];
    assert_eq!(database.slot_names(), expected);
}

/// What was committed while nothing ran is given commit by commit with
/// `every: commit`: an order that was new and then cancelled is both.
#[test]
fn every_commit_after_a_restart() {
    let Some(database) = Database::new("commits") else {
        return;
    };
    let directory = directory("commits");
    configure(&directory, &database, true, ", every: commit");
    nq(&directory, &["run", "--once"]);
    database.execute("INSERT INTO orders VALUES (1, 7, 10)");
    database.execute("UPDATE orders SET total = 0 WHERE id = 1");
    database.execute("DELETE FROM orders WHERE id = 1");

    nq(&directory, &["run", "grouped", "--once"]);
    let log = fs::read_to_string(directory.join("grouped.changes")).expect("the log");
    let changes: Vec<&str> = log.lines().filter(|l| l.contains("\"change\"")).collect();
    assert_eq!(changes.len(), 3, "{log}");
}

/// Without `slot:` the slot is named from the source; a view that is removed
/// leaves its slot, which the next run names with what drops it.
#[test]
fn a_removed_view_leaves_its_slot_behind() {
    let Some(database) = Database::new("removed") else {
        return;
    };
    let directory = directory("removed");
    configure(&directory, &database, false, "");
    nq(&directory, &["run", "--once"]);
    assert_eq!(database.slot_names(), ["nq_shop_grouped", "nq_shop_kept"]);

    let text = fs::read_to_string(directory.join("nq.yaml")).expect("nq.yaml");
    let kept: Vec<&str> = text.lines().filter(|l| !l.contains("grouped:")).collect();
    fs::write(directory.join("nq.yaml"), kept.join("\n")).expect("nq.yaml");
    let output = nq(&directory, &["run", "--once"]);
    let said = String::from_utf8_lossy(&output.stderr);
    let drop = "SELECT pg_drop_replication_slot('nq_shop_grouped')";
    assert!(said.contains(drop), "{said}");
    assert!(!said.contains("'nq_shop_kept'"), "{said}");
}
