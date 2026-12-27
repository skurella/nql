//! `nq run` over places and restarts: what a review found, each run as a user
//! would.

use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::thread;
use std::time::{Duration, Instant};

const NQ: &str = env!("CARGO_BIN_EXE_nq");

fn directory(name: &str) -> PathBuf {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("places")
        .join(name);
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).expect("a directory");
    path
}

fn write(directory: &Path, file: &str, text: &str) {
    fs::write(directory.join(file), text).expect("a file");
}

fn append(directory: &Path, file: &str, text: &str) {
    let file = OpenOptions::new().append(true).open(directory.join(file));
    file.expect("a file")
        .write_all(text.as_bytes())
        .expect("appended");
}

fn read(directory: &Path, file: &str) -> String {
    fs::read_to_string(directory.join(file)).unwrap_or_default()
}

fn nq(directory: &Path, args: &[&str]) -> (Output, String) {
    let output = Command::new(NQ)
        .args(args)
        .current_dir(directory)
        .stdin(Stdio::null())
        .output()
        .expect("nq runs");
    let said = String::from_utf8_lossy(&output.stderr).into_owned();
    (output, said)
}

const ORDERS: &str = "{\"id\":1,\"total\":10}\n{\"id\":2,\"total\":20}\n";

/// A source of orders, and these views of it, with a state.
fn configure(directory: &Path, views: &str) {
    write(directory, "orders.ndjson", ORDERS);
    write(
        directory,
        "nq.yaml",
        &format!(
            "sources:\n  orders: {{package: json, location: orders.ndjson, \
             type: \"struct(id: int, total: int)\"}}\nstate: state\nviews:\n{views}"
        ),
    );
}

fn view(name: &str, to: &str) -> String {
    format!("  {name}: {{query: 'orders.{{id}}', to: '{to}'}}\n")
}

/// The lines of a running `nq run` on standard error.
struct Running {
    child: Child,
    lines: Receiver<String>,
    said: Vec<String>,
}

impl Running {
    fn start(directory: &Path) -> Running {
        let mut child = Command::new(NQ)
            .arg("run")
            .current_dir(directory)
            .stdin(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("nq runs");
        let stderr = child.stderr.take().expect("piped");
        let (send, lines) = channel();
        thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                let _ = send.send(line);
            }
        });
        Running {
            child,
            lines,
            said: Vec::new(),
        }
    }

    /// Waits for a line that holds `what`.
    fn wait(&mut self, what: &str) {
        let until = Instant::now() + Duration::from_secs(60);
        loop {
            let left = until.saturating_duration_since(Instant::now());
            let Ok(line) = self.lines.recv_timeout(left) else {
                panic!("no '{what}' in {:#?}", self.said);
            };
            let found = line.contains(what);
            self.said.push(line);
            if found {
                return;
            }
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn a_view_whose_place_is_locked_starts_again_and_says_so_once() {
    let directory = directory("locked");
    configure(&directory, &view("v", "sqlite:out.db?table=t"));
    let mut running = Running::start(&directory);
    running.wait("v: 2 rows, up to date");

    // Another program holds the file for longer than a write waits.
    let other = rusqlite::Connection::open(directory.join("out.db")).expect("the file");
    other.execute_batch("BEGIN EXCLUSIVE").expect("locked");
    append(&directory, "orders.ndjson", "{\"id\":3,\"total\":30}\n");
    running.wait("database is locked");
    running.wait("v: trying again");
    let (status, _) = nq(&directory, &["status"]);
    let status = String::from_utf8_lossy(&status.stdout).into_owned();
    assert!(status.contains("failing, and trying again:"), "{status}");

    // Long enough for one more try to fail, which is not said.
    thread::sleep(Duration::from_secs(13));
    other.execute_batch("COMMIT").expect("unlocked");
    running.wait("v: back");
    let failures = running.said.iter().filter(|l| l.contains("locked")).count();
    assert_eq!(failures, 1, "{:#?}", running.said);
    let count: i64 = other
        .query_row("SELECT count(*) FROM t", [], |row| row.get(0))
        .expect("rows");
    assert_eq!(count, 3);
    let (status, _) = nq(&directory, &["status"]);
    let status = String::from_utf8_lossy(&status.stdout).into_owned();
    assert!(!status.contains("failing"), "{status}");
}

#[test]
fn one_file_by_three_names_is_taken_once() {
    let directory = directory("names");
    fs::create_dir(directory.join("sub")).expect("a directory");
    let absolute = directory.join("out.ndjson").display().to_string();
    let views = view("a", "out.ndjson") + &view("b", &absolute) + &view("c", "sub/../out.ndjson");
    configure(&directory, &views);
    let (_, said) = nq(&directory, &["run", "--once"]);
    let refused = said.matches("both take").count();
    assert_eq!(refused, 2, "{said}");
    assert!(said.contains("a: 2 rows, up to date"), "{said}");
}

#[test]
fn a_table_in_another_case_is_the_same_table() {
    let directory = directory("case");
    let views = view("a", "sqlite:out.db?table=t") + &view("b", "sqlite:./out.db?table=T");
    configure(&directory, &views);
    let (_, said) = nq(&directory, &["run", "--once"]);
    assert!(
        said.contains("views 'a' and 'b' both take the table t"),
        "{said}"
    );
}

#[test]
fn a_view_is_not_kept_in_what_it_reads() {
    let directory = directory("own");
    let views = view("own", "orders.ndjson")
        + "  chain: {query: 'orders.{id}', to: 'first.ndjson'}\n"
        + "  after: {query: 'first.{id}', to: 'second.ndjson'}\n"
        + "  one: {query: 'two.{id}', to: 'one.ndjson'}\n"
        + "  two: {query: 'one.{id}', to: 'two.ndjson'}\n";
    configure(&directory, &views);
    let text = read(&directory, "nq.yaml").replace(
        "state: state",
        "  first: {package: json, location: first.ndjson, type: \"struct(id: int)\"}\n\
         \x20 one: {package: json, location: ./one.ndjson, type: \"struct(id: int)\"}\n\
         \x20 two: {package: json, location: two.ndjson, type: \"struct(id: int)\"}\nstate: state",
    );
    write(&directory, "nq.yaml", &text);
    write(&directory, "first.ndjson", "{\"id\":1}\n");
    let (_, said) = nq(&directory, &["run", "--once"]);
    assert!(
        said.contains("own: reads the place it is kept in"),
        "{said}"
    );
    assert!(
        said.contains("one: reads the place it is kept in, through the views 'two'"),
        "{said}"
    );
    assert!(
        said.contains("two: reads the place it is kept in"),
        "{said}"
    );
    // A view may read another's place.
    assert!(
        said.contains("after: ") && said.contains("up to date"),
        "{said}"
    );
    assert_eq!(read(&directory, "orders.ndjson"), ORDERS);

    let (out, said) = nq(
        &directory,
        &[
            "--follow",
            "it.{id}",
            "orders.ndjson",
            "-o",
            "./orders.ndjson",
        ],
    );
    assert!(!out.status.success(), "{said}");
    assert!(said.contains("reads the place it is kept in"), "{said}");
    assert_eq!(read(&directory, "orders.ndjson"), ORDERS);
}

#[test]
fn a_password_is_not_shown() {
    let directory = directory("password");
    let to = "postgres://me:hunter2@localhost:1/db?table=t";
    configure(&directory, &(view("a", to) + &view("b", to)));
    let (out, said) = nq(&directory, &["run", "--once"]);
    assert!(
        said.contains("both take the table t of postgres://localhost:1/db"),
        "{said}"
    );
    assert!(!said.contains("hunter2"), "{said}");
    assert!(!String::from_utf8_lossy(&out.stdout).contains("hunter2"));
}

#[test]
fn rows_deleted_by_hand_say_how_to_start_over() {
    let directory = directory("deleted");
    write(&directory, "orders.ndjson", ORDERS);
    write(
        &directory,
        "nq.yaml",
        "sources:\n  orders: {package: json, location: orders.ndjson, \
         type: \"struct(id: int, total: int)\"}\nstate: state\nviews:\n  \
         v: {query: 'group(orders, by: {id}).{id, n: count(value)}', to: 'sqlite:out.db?table=t'}\n",
    );
    let (out, said) = nq(&directory, &["run", "--once"]);
    assert!(out.status.success(), "{said}");
    let connection = rusqlite::Connection::open(directory.join("out.db")).expect("the file");
    connection.execute("DELETE FROM t", []).expect("deleted");
    append(&directory, "orders.ndjson", "{\"id\":1,\"total\":5}\n");
    let (out, said) = nq(&directory, &["run", "--once"]);
    assert!(!out.status.success(), "{said}");
    assert!(
        said.contains("a change of a row that is not there"),
        "{said}"
    );
    assert!(said.contains("--rebuild starts it over"), "{said}");
}

#[test]
fn a_line_added_by_hand_is_cut_off_and_said() {
    let directory = directory("cut");
    configure(&directory, &view("v", "out.ndjson"));
    let (out, said) = nq(&directory, &["run", "--once"]);
    assert!(out.status.success(), "{said}");
    append(&directory, "out.ndjson", "{\"id\":99}\n{\"id\":98}");
    let (out, said) = nq(&directory, &["run", "--once"]);
    assert!(out.status.success(), "{said}");
    assert!(
        said.contains("out.ndjson: cut off 2 lines after the last saved position"),
        "{said}"
    );
    assert_eq!(read(&directory, "out.ndjson"), "{\"id\":1}\n{\"id\":2}\n");
}

#[test]
fn a_csv_file_that_grows_is_read_with_the_types_it_began_with() {
    let directory = directory("csv");
    write(&directory, "orders.csv", "id,total,note\n1,10,a\n2,20,b\n");
    write(
        &directory,
        "nq.yaml",
        "sources:\n  orders: orders.csv\nstate: state\nviews:\n  \
         v: {query: 'orders.{id, total}', to: 'out.ndjson'}\n",
    );
    let (out, said) = nq(&directory, &["run", "--once"]);
    assert!(out.status.success(), "{said}");
    // Inferred now, `total` would be a decimal and `note` optional.
    append(&directory, "orders.csv", "3,30,\n4,1.5,d\n");
    let (_, said) = nq(&directory, &["run", "--once"]);
    assert!(!said.contains("belongs to another view"), "{said}");
    assert!(!said.contains("--rebuild starts it over"), "{said}");
    assert!(said.contains("total") && said.contains("1.5"), "{said}");
    let (status, said) = nq(&directory, &["status"]);
    let status = String::from_utf8_lossy(&status.stdout).into_owned();
    assert!(!status.contains("another query"), "{status}{said}");
}

#[test]
fn a_view_whose_server_drops_it_goes_on_from_its_state() {
    let Ok(server) = std::env::var("NQL_TEST_POSTGRES") else {
        println!("skipped: NQL_TEST_POSTGRES is not set");
        return;
    };
    let name = format!("nql_places_{}", std::process::id());
    let mut admin = postgres::Client::connect(&server, postgres::NoTls).expect("the server");
    let drop = format!("DROP DATABASE IF EXISTS {name} WITH (FORCE)");
    admin.batch_execute(&drop).expect("no database");
    admin
        .batch_execute(&format!("CREATE DATABASE {name} TEMPLATE template0"))
        .expect("a database");
    let (base, _) = server.rsplit_once('/').expect("a url with a database");
    let url = format!("{base}/{name}");
    let mut client = postgres::Client::connect(&url, postgres::NoTls).expect("the database");
    client
        .batch_execute("CREATE TABLE t (id int PRIMARY KEY); INSERT INTO t VALUES (1)")
        .expect("a table");

    let directory = directory("dropped");
    let slot = format!("nq_places_{}", std::process::id());
    write(
        &directory,
        "nq.yaml",
        &format!(
            "sources:\n  db: {{package: postgres, url: '{url}', slot: {slot}}}\n\
             state: state\nviews:\n  v: {{query: 'db.t.{{id}}', to: 'out.ndjson'}}\n"
        ),
    );
    let mut running = Running::start(&directory);
    running.wait("v: 1 row, up to date");
    client
        .execute(
            "SELECT pg_terminate_backend(pid) FROM pg_stat_activity \
             WHERE datname = $1 AND pid != pg_backend_pid()",
            &[&name],
        )
        .expect("dropped");
    client
        .batch_execute("INSERT INTO t VALUES (2)")
        .expect("a row");
    running.wait("v: trying again");
    running.wait("v: back");
    let until = Instant::now() + Duration::from_secs(20);
    while read(&directory, "out.ndjson") != "{\"id\":1}\n{\"id\":2}\n" {
        assert!(Instant::now() < until, "{}", read(&directory, "out.ndjson"));
        thread::sleep(Duration::from_millis(100));
    }
    std::mem::drop(running);
    thread::sleep(Duration::from_millis(500));
    client
        .batch_execute(&format!(
            "SELECT pg_drop_replication_slot(slot_name) FROM pg_replication_slots \
             WHERE slot_name LIKE '{slot}%' AND database = current_database()"
        ))
        .expect("slots");
    std::mem::drop(client);
    admin.batch_execute(&drop).expect("dropped");
}

#[test]
fn a_view_writes_no_table_of_a_database_that_it_reads() {
    let directory = directory("tables");
    let connection = rusqlite::Connection::open(directory.join("shop.db")).expect("a file");
    connection
        .execute_batch(
            "CREATE TABLE orders (id INTEGER PRIMARY KEY); INSERT INTO orders VALUES (1)",
        )
        .expect("a table");
    write(
        &directory,
        "nq.yaml",
        "sources:\n  shop: shop.db\nviews:\n  \
         over: {query: 'shop.orders.{id}', to: 'sqlite:./shop.db?table=Orders'}\n  \
         beside: {query: 'shop.orders.{id}', to: 'sqlite:shop.db?table=copy'}\n",
    );
    let (_, said) = nq(&directory, &["run", "--once"]);
    assert!(
        said.contains("over: reads the place it is kept in"),
        "{said}"
    );
    assert!(said.contains("beside: 1 row, up to date"), "{said}");
}
