//! `nq run` with a state, killed with SIGKILL at random moments while its
//! sources grow: after the last start every place holds what the query gives,
//! no row twice, and a change log read from its start says one sequence.

mod guard;

use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{ChildStderr, Command, Output, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::thread;
use std::time::Duration;

use guard::Guarded;

const NQ: &str = env!("CARGO_BIN_EXE_nq");

const QUERIES: [(&str, &str); 3] = [
    ("plain", "orders[total > 20].{id, total}"),
    (
        "grouped",
        "group(orders, by: {customer}).{customer, n: count(value), total: sum(value.total)}",
    ),
    (
        "joined",
        "customers.{me: id, name, spent: sum(orders[customer = me].total)}",
    ),
];

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

fn directory(name: &str) -> PathBuf {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("restart")
        .join(name);
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).expect("a directory");
    path
}

/// The sources and the views: each query into a table, a file of lines and a
/// log of changes.
fn configure(directory: &Path, state: &str, facts: bool) {
    let facts = match facts {
        true => ", event_time: at, lateness: 5s, unique: id",
        false => "",
    };
    let mut text = format!(
        "sources:
  orders: {{package: json, location: orders.ndjson, type: \"struct(id: int, customer: int, total: int, at: timestamp)\"{facts}}}
  customers: {{package: json, location: customers.ndjson, type: \"struct(id: int, name: text)\"}}
",
    );
    text.push_str(&format!("state: {state}\nviews:\n"));
    for (name, query) in QUERIES {
        for (place, to) in [
            ("table", format!("\"sqlite:views.db?table={name}\"")),
            ("lines", format!("{name}.ndjson")),
            ("log", format!("{name}.changes")),
        ] {
            text.push_str(&format!(
                "  {name}_{place}:\n    query: '{query}'\n    to: {to}\n"
            ));
        }
    }
    fs::write(directory.join("nq.yaml"), text).expect("nq.yaml");
}

fn append(directory: &Path, file: &str, lines: &str) {
    let file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(directory.join(file));
    file.expect("a source")
        .write_all(lines.as_bytes())
        .expect("lines appended");
}

/// A few new rows of the sources.
fn grow(directory: &Path, rng: &mut Rng, next: &mut u64) {
    let mut orders = String::new();
    for _ in 0..rng.below(20) {
        *next += 1;
        // Now and then a row that came before comes again, and another comes
        // long after its time.
        if rng.below(8) == 0 {
            let before = fs::read_to_string(directory.join("orders.ndjson")).expect("orders");
            let before: Vec<&str> = before.lines().collect();
            if !before.is_empty() {
                let again = before[rng.below(before.len() as u64) as usize];
                orders.push_str(&format!("{again}\n"));
            }
        }
        let (customer, total) = (rng.below(8), rng.below(50));
        let late = if rng.below(10) == 0 { 100 } else { 0 };
        let second = *next - (*next).min(late);
        let (minute, second) = (second / 60 % 60, second % 60);
        orders.push_str(&format!(
            "{{\"id\":{next},\"customer\":{customer},\"total\":{total},\
             \"at\":\"2026-01-01T00:{minute:02}:{second:02}Z\"}}\n"
        ));
    }
    append(directory, "orders.ndjson", &orders);
    if rng.below(5) == 0 {
        *next += 1;
        let id = rng.below(8);
        let customer = format!("{{\"id\":{id},\"name\":\"c{next}\"}}\n");
        append(directory, "customers.ndjson", &customer);
    }
}

fn nq(directory: &Path, args: &[&str]) -> Output {
    Command::new(NQ)
        .args(args)
        .current_dir(directory)
        .stdin(Stdio::null())
        .output()
        .expect("nq runs")
}

/// The rows a query of `nq` gives, one of JSON each.
fn rows(directory: &Path, args: &[&str]) -> Vec<String> {
    let output = nq(directory, args);
    let said = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{args:?}: {said}");
    let out = String::from_utf8(output.stdout).expect("text");
    out.lines().map(str::to_string).collect()
}

fn sorted(mut rows: Vec<String>) -> Vec<String> {
    rows.sort();
    rows
}

/// A log says one sequence: its messages count up from 0, and the header of
/// each new writer names the message it goes on after.
fn one_sequence(path: &Path) {
    let text = fs::read_to_string(path).expect("the log");
    let lines: Vec<&str> = text.lines().collect();
    let torn = |line: &str| line.starts_with('\u{18}');
    let (mut stream, mut next) = (String::new(), 0);
    for (number, line) in lines.iter().enumerate() {
        // A line a stop cut short is marked by the one after it.
        if torn(line) || lines.get(number + 1).is_some_and(|after| torn(after)) {
            continue;
        }
        let line: serde_json::Value = serde_json::from_str(line).expect("a line of JSON");
        let at = format!("{}: line {number}", path.display());
        if let Some(new) = line["stream"].as_str() {
            let last = (next > 0).then(|| (std::mem::take(&mut stream), next - 1));
            stream = new.to_string();
            let after = line.get("after").map(|after| {
                let stream = after["stream"].as_str().expect("a stream");
                (stream.to_string(), after["n"].as_u64().expect("a number"))
            });
            assert_eq!(after, last, "{at}");
            continue;
        }
        assert_eq!(line["n"], next, "{at}");
        // A value in parts is one message.
        if line["more"] != true {
            next += 1;
        }
    }
}

fn check(directory: &Path) {
    let output = nq(directory, &["run", "--once"]);
    let said = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "the last run: {said}");
    for (name, query) in QUERIES {
        let run = rows(directory, &[query, "-t", "ndjson"]);
        let table = format!("it.{name}.{{*}}");
        let table = rows(directory, &[&table, "views.db", "-t", "ndjson"]);
        let without_id = |row: &String| {
            let mut row: serde_json::Value = serde_json::from_str(row).expect("a row");
            row.as_object_mut().expect("a struct").remove("nq_id");
            row
        };
        let as_values = |rows: &[String]| {
            let rows = rows.iter().map(|row| without_id(row).to_string());
            sorted(rows.collect())
        };
        assert_eq!(as_values(&table), as_values(&run), "{name}: the table");

        let lines = fs::read_to_string(directory.join(format!("{name}.ndjson")));
        let lines: Vec<String> = lines.expect("lines").lines().map(str::to_string).collect();
        assert_eq!(as_values(&lines), as_values(&run), "{name}: the lines");
        assert_eq!(lines.len(), run.len(), "{name}: the lines");

        let log = format!("{name}.changes");
        let value = rows(directory, &["it", &log, "-t", "ndjson"]);
        assert_eq!(as_values(&value), as_values(&run), "{name}: the log");
        one_sequence(&directory.join(log));
    }
}

const VIEWS: u64 = 9;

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

/// Kills `nq run` `kills` times at random moments while the sources grow.
fn killed(name: &str, state: &str, seed: u64, kills: u32, facts: bool) {
    let directory = directory(name);
    configure(&directory, state, facts);
    let mut rng = Rng(seed);
    let mut next = 0;
    append(&directory, "orders.ndjson", "");
    append(
        &directory,
        "customers.ndjson",
        "{\"id\":1,\"name\":\"ann\"}\n",
    );
    grow(&directory, &mut rng, &mut next);

    for _ in 0..kills {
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

        // Killed at a random moment: while it starts, or once some of its views
        // are up to date and the sources grow.
        let up = rng.below(VIEWS + 1);
        let mut heard = Vec::new();
        while heard.len() < up as usize {
            match said.recv_timeout(Duration::from_secs(30)) {
                Ok(line) if line.ends_with("up to date") => heard.push(line),
                Ok(line) if line.contains("set aside") => {}
                // What a killed run wrote past its saved position, cut off.
                Ok(line) if line.contains(": cut off ") => {}
                Ok(line) => panic!("nq said: {line}"),
                Err(error) => panic!("after {heard:?}: {error}"),
            }
        }
        for _ in 0..rng.below(8) {
            thread::sleep(Duration::from_millis(rng.below(25)));
            grow(&directory, &mut rng, &mut next);
        }
        thread::sleep(Duration::from_millis(rng.below(30)));
        if let Some(status) = child.try_wait().expect("a child") {
            let said: Vec<String> = said.iter().collect();
            panic!("nq ended on its own, {status}: {said:?}");
        }
        child.kill().expect("killed");
        child.wait().expect("ended");
        grow(&directory, &mut rng, &mut next);
    }
    check(&directory);
}

#[test]
fn killed_with_a_directory_of_state() {
    for seed in [3, 4] {
        killed(&format!("directory{seed}"), ".nq/state", seed, 25, false);
    }
}

/// Copies and late rows stay set aside over restarts: the ids seen are kept in
/// the state.
#[test]
fn killed_over_a_source_with_facts() {
    killed("facts", ".nq/state", 9, 25, true);
    let state = Path::new(env!("CARGO_TARGET_TMPDIR")).join("restart/facts/.nq/state");
    let query = "count(it.state[node = \"memory.orders\"])";
    let found = state.join("plain_table.db").display().to_string();
    let count = rows(&state, &[query, &found]);
    assert!(count[0].trim() != "0", "{count:?}");
}

#[test]
fn killed_with_the_state_in_a_database() {
    killed(
        "database",
        "{package: sqlite, path: state.db}",
        5,
        25,
        false,
    );
}

const FINAL: [(&str, &str); 2] = [
    (
        "windows",
        "group(orders, by: {w: truncate(ts, \"10 seconds\")}).{w, n: count(value), total: sum(value.total)}",
    ),
    (
        "unpaid",
        "(orders.{o: id, t: ts, paid: payments[order_id = o and ts >= t and ts < add_seconds(t, 5)]})[count(paid) = 0].{o, t}",
    ),
];

/// The time `seconds` after the start, as JSON writes it.
fn at(seconds: u64) -> String {
    let (hour, minute, second) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    format!("2026-01-01T{hour:02}:{minute:02}:{second:02}Z")
}

/// A few new orders, and payments of some of them a little after.
fn trade(directory: &Path, rng: &mut Rng, next: &mut u64, clock: &mut u64) {
    let (mut orders, mut payments) = (String::new(), String::new());
    for _ in 0..rng.below(20) {
        *next += 1;
        *clock += rng.below(3);
        let (total, ts) = (rng.below(50), at(*clock));
        orders.push_str(&format!(
            "{{\"id\":{next},\"ts\":\"{ts}\",\"total\":{total}}}\n"
        ));
        if rng.below(2) == 0 {
            let ts = at(*clock + rng.below(8));
            payments.push_str(&format!("{{\"order_id\":{next},\"ts\":\"{ts}\"}}\n"));
        }
    }
    append(directory, "orders.ndjson", &orders);
    append(directory, "payments.ndjson", &payments);
}

/// Each final row once, over kills: what waits is in the state.
#[test]
fn killed_while_rows_become_final() {
    for seed in [11, 12] {
        let directory = directory(&format!("final{seed}"));
        let facts = "event_time: ts, lateness: 10s";
        let mut config = format!(
            "sources:
  orders: {{package: json, location: orders.ndjson, type: \"struct(id: int, ts: timestamp, total: int)\", {facts}}}
  payments: {{package: json, location: payments.ndjson, type: \"struct(order_id: int, ts: timestamp)\", {facts}}}
state: .nq/state
views:
"
        );
        for (name, query) in FINAL {
            config.push_str(&format!(
                "  {name}:\n    query: '{query}'\n    to: {name}.ndjson\n    final: true\n"
            ));
        }
        fs::write(directory.join("nq.yaml"), config).expect("nq.yaml");
        let mut rng = Rng(seed);
        let (mut next, mut clock) = (0, 0);
        trade(&directory, &mut rng, &mut next, &mut clock);

        for _ in 0..25 {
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
            let up = rng.below(FINAL.len() as u64 + 1);
            let mut heard = Vec::new();
            while heard.len() < up as usize {
                match said.recv_timeout(Duration::from_secs(30)) {
                    Ok(line) if line.ends_with("up to date") => heard.push(line),
                    // What a killed run wrote past its saved position.
                    Ok(line) if line.contains(": cut off ") => {}
                    Ok(line) => panic!("nq said: {line}"),
                    Err(error) => panic!("after {heard:?}: {error}"),
                }
            }
            for _ in 0..rng.below(8) {
                thread::sleep(Duration::from_millis(rng.below(25)));
                trade(&directory, &mut rng, &mut next, &mut clock);
            }
            thread::sleep(Duration::from_millis(rng.below(30)));
            if let Some(status) = child.try_wait().expect("a child") {
                let said: Vec<String> = said.iter().collect();
                panic!("nq ended on its own, {status}: {said:?}");
            }
            child.kill().expect("killed");
            child.wait().expect("ended");
            trade(&directory, &mut rng, &mut next, &mut clock);
        }

        // Rows an hour later close all there was.
        // On the start of a window, which is then told by its time.
        let later = at(clock / 10 * 10 + 3600);
        let last = format!("{{\"id\":0,\"ts\":\"{later}\",\"total\":0}}\n");
        append(&directory, "orders.ndjson", &last);
        let last = format!("{{\"order_id\":-1,\"ts\":\"{later}\"}}\n");
        append(&directory, "payments.ndjson", &last);
        let output = nq(&directory, &["run", "--once"]);
        let said = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "the last run: {said}");

        for (name, query) in FINAL {
            let mut run = rows(&directory, &[query, "-t", "ndjson"]);
            // The last row's own is still open.
            run.retain(|row| !row.contains(&later));
            let text = fs::read_to_string(directory.join(format!("{name}.ndjson")));
            let lines = text.expect("lines").lines().map(str::to_string).collect();
            assert!(run.len() > 20, "{name}: {run:?}");
            assert_eq!(sorted(lines), sorted(run), "{name}");
        }
    }
}

#[test]
fn a_second_process_and_another_query_are_refused() {
    let directory = directory("refused");
    configure(&directory, ".nq/state", false);
    append(
        &directory,
        "customers.ndjson",
        "{\"id\":1,\"name\":\"ann\"}\n",
    );
    append(
        &directory,
        "orders.ndjson",
        "{\"id\":1,\"customer\":1,\"total\":30,\"at\":\"2026-01-01T00:00:00Z\"}\n",
    );
    let mut first = Command::new(NQ)
        .args(["run", "plain_table"])
        .current_dir(&directory)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("nq starts")
        .guarded();
    let lock = directory.join(".nq/state/plain_table.db");
    while !lock.exists() {
        thread::sleep(Duration::from_millis(10));
    }
    let second = nq(&directory, &["run", "plain_table", "--once"]);
    let said = String::from_utf8_lossy(&second.stderr);
    assert!(!second.status.success());
    assert!(said.contains("another process keeps this view"), "{said}");
    first.kill().expect("killed");
    first.wait().expect("ended");

    let once = nq(&directory, &["run", "plain_table", "--once"]);
    assert!(once.status.success());
    let text = fs::read_to_string(directory.join("nq.yaml")).expect("nq.yaml");
    fs::write(
        directory.join("nq.yaml"),
        text.replace("total > 20", "total > 2"),
    )
    .expect("nq.yaml");
    let other = nq(&directory, &["run", "plain_table", "--once"]);
    let said = String::from_utf8_lossy(&other.stderr);
    assert!(!other.status.success());
    assert!(said.contains("the query was `"), "{said}");
    assert!(said.contains("--rebuild"), "{said}");
    let rebuilt = nq(&directory, &["run", "plain_table", "--once", "--rebuild"]);
    assert!(rebuilt.status.success());
    let kept = nq(&directory, &["run", "plain_table", "--once"]);
    assert!(kept.status.success());
}

/// The lines of a file, once there are `count`.
fn lines_at(path: &Path, count: usize) -> Vec<String> {
    for _ in 0..1000 {
        let text = fs::read_to_string(path).unwrap_or_default();
        if text.lines().count() >= count {
            return text.lines().map(str::to_string).collect();
        }
        thread::sleep(Duration::from_millis(10));
    }
    panic!("{}: not {count} lines", path.display());
}

/// `nq --follow` with `--state` goes on after a kill, and with `--every commit`
/// each read of the file is a message of its own.
#[test]
fn follow_with_a_state_goes_on() {
    let directory = directory("follow_state");
    let follow = |args: &[&str]| {
        Command::new(NQ)
            .args([
                "--follow",
                "it[n::int > 0].{n: n::int}",
                "app.ndjson",
                "--state",
                ".state",
            ])
            .args(args)
            .current_dir(&directory)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("nq starts")
            .guarded()
    };
    for (args, out, kind) in [
        (&["-o", "out.ndjson"][..], "out.ndjson", "lines"),
        (
            &["-o", "out.changes", "--every", "commit"],
            "out.changes",
            "log",
        ),
    ] {
        let _ = fs::remove_dir_all(directory.join(".state"));
        fs::write(directory.join("app.ndjson"), "{\"n\":1}\n").expect("the source");
        // The lines of the place after each row that came.
        let header = usize::from(kind == "log");
        let mut child = follow(args);
        lines_at(&directory.join(out), header + 1);
        append(&directory, "app.ndjson", "{\"n\":2}\n");
        lines_at(&directory.join(out), header + 2);
        child.kill().expect("killed");
        child.wait().expect("ended");

        append(&directory, "app.ndjson", "{\"n\":3}\n");
        let mut child = follow(args);
        // A new writer of a log adds a header.
        let lines = lines_at(&directory.join(out), 2 * header + 3);
        child.kill().expect("killed");
        child.wait().expect("ended");
        match kind {
            "lines" => assert_eq!(lines, ["{\"n\":1}", "{\"n\":2}", "{\"n\":3}"]),
            _ => {
                assert_eq!(lines.len(), 5, "{lines:?}");
                one_sequence(&directory.join(out));
                let value = rows(&directory, &["it", out, "-t", "ndjson"]);
                assert_eq!(value, ["{\"n\":1}", "{\"n\":2}", "{\"n\":3}"]);
            }
        }
    }
}

/// `nq status` reads the states: before anything ran, and while sources have
/// more than the views have read.
#[test]
fn status_says_where_the_views_are() {
    let directory = directory("status");
    configure(&directory, ".nq/state", false);
    append(
        &directory,
        "customers.ndjson",
        "{\"id\":1,\"name\":\"ann\"}\n",
    );
    append(&directory, "orders.ndjson", "");
    let status = |view: &str| {
        let output = nq(&directory, &["status", view]);
        assert!(output.status.success());
        String::from_utf8(output.stdout).expect("text")
    };
    assert_eq!(status("grouped_table"), "grouped_table: no state yet\n");
    assert!(nq(&directory, &["run", "--once"]).status.success());
    let line = "{\"id\":1,\"customer\":1,\"total\":30,\"at\":\"2026-01-01T00:00:00Z\"}\n";
    append(&directory, "orders.ndjson", line);
    let said = status("grouped_table");
    let behind = format!("source orders: at 0, {} bytes behind", line.len());
    assert!(said.contains(&behind), "{said}");
    assert!(said.contains("positions and what the view is"), "{said}");
    assert!(nq(&directory, &["run", "--once"]).status.success());
    let said = status("grouped_table");
    assert!(said.contains(", 1 row\n"), "{said}");
    assert!(said.contains(", 0 bytes behind"), "{said}");
    assert!(said.contains("`group(orders, by: {customer})`"), "{said}");
}
