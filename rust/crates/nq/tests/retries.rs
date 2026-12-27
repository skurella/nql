//! A view that `nq run` starts again after a failure: what it must not lose by
//! it, when it must not be started, and what is said.

mod guard;

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use guard::{Guard, Guarded};

const NQ: &str = env!("CARGO_BIN_EXE_nq");

const ROWS: &str = "struct(id: int, total: int)";

fn row(id: u32) -> String {
    format!("{{\"id\":{id},\"total\":1}}\n")
}

/// A directory with `nq.yaml`, and `nq` run in it.
struct Place(PathBuf);

impl Place {
    fn new(name: &str, config: &str) -> Place {
        let path = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join("retries")
            .join(name);
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("a directory");
        let place = Place(path);
        place.write("nq.yaml", config);
        place
    }

    fn write(&self, file: &str, text: &str) {
        fs::write(self.0.join(file), text).expect("written");
    }

    fn add(&self, file: &str, text: &str) {
        let mut file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.0.join(file))
            .expect("opened");
        file.write_all(text.as_bytes()).expect("written");
    }

    fn read(&self, file: &str) -> String {
        fs::read_to_string(self.0.join(file)).unwrap_or_default()
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(NQ);
        command.args(args).current_dir(&self.0).stdin(Stdio::null());
        command
    }

    fn output(&self, args: &[&str]) -> Output {
        self.command(args).output().expect("nq runs")
    }

    /// What `nq` said, on both outputs.
    fn said(&self, args: &[&str]) -> (Option<i32>, String) {
        let output = self.output(args);
        let said = [output.stdout, output.stderr].concat();
        let said = String::from_utf8_lossy(&said).into_owned();
        (output.status.code(), said)
    }

    /// `nq run`, its messages in `log`.
    fn start(&self, args: &[&str]) -> Guard {
        let log = fs::File::create(self.0.join("log")).expect("a log");
        self.command(args)
            .stdout(Stdio::null())
            .stderr(log)
            .spawn()
            .expect("nq starts")
            .guarded()
    }

    fn until(&self, what: &str, holds: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(60);
        while !holds() {
            assert!(Instant::now() < deadline, "{what}: {}", self.read("log"));
            thread::sleep(Duration::from_millis(30));
        }
    }

    /// Waits until the log says `what`.
    fn heard(&self, what: &str) {
        self.until(what, || self.read("log").contains(what));
    }
}

/// Ctrl-C; the exit code, which comes soon.
fn interrupt(mut child: Guard) -> Option<i32> {
    let interrupted = Command::new("kill")
        .args(["-INT", &child.id().to_string()])
        .status()
        .expect("kill runs");
    assert!(interrupted.success());
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(status) = child.try_wait().expect("a child") {
            return status.code();
        }
        assert!(Instant::now() < deadline, "Ctrl-C did not end it");
        thread::sleep(Duration::from_millis(20));
    }
}

fn ended(mut child: Guard) -> Option<i32> {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        if let Some(status) = child.try_wait().expect("a child") {
            return status.code();
        }
        assert!(Instant::now() < deadline, "it did not end");
        thread::sleep(Duration::from_millis(20));
    }
}

/// A line that cannot be read, then the same file put right.
fn fail_once(place: &Place, file: &str) {
    let good = place.read(file);
    place.add(file, "{\"id\":x}\n");
    place.heard("trying again");
    place.write(file, &good);
}

#[test]
fn what_a_state_belongs_to_does_not_depend_on_the_other_views() {
    let config = "sources:
  people: {path: people.ndjson, type: \"struct(id: int, name: text)\"}
  orders: {path: orders.ndjson, type: \"struct(id: int, who: int)\"}
  visits: {path: visits.ndjson, type: \"struct(at: int, person: int)\"}
links:
  orders.person: {to: people, on: {who: id}, one: true}
state: state
views:
  named: {query: \"orders.{id, name: person.name}\", to: named.changes}
  visits: {query: \"visits.{at, person}\", to: visits-out.ndjson}
";
    let place = Place::new("links", config);
    place.write("people.ndjson", "{\"id\":1,\"name\":\"ann\"}\n");
    place.write("orders.ndjson", "{\"id\":1,\"who\":1}\n");
    place.write("visits.ndjson", "{\"at\":1,\"person\":1}\n");

    // All, one alone, and all again: none is refused.
    for args in [
        &["run", "--once"][..],
        &["run", "--once", "visits"],
        &["run", "--once"],
    ] {
        let (code, said) = place.said(args);
        assert_eq!(code, Some(0), "{args:?}: {said}");
    }

    // Started again, a view is prepared alone.
    let child = place.start(&["run"]);
    place.heard("visits: 1 row, up to date");
    fail_once(&place, "visits.ndjson");
    place.heard("visits: back");
    assert_eq!(interrupt(child), Some(0), "{}", place.read("log"));
}

#[test]
fn standard_input_is_not_read_again() {
    let config = format!(
        "sources:
  p: {{package: json, location: \"-\", type: \"{ROWS}\"}}
views:
  v: {{query: p, to: \"sqlite:out.db?table=t\"}}
"
    );
    let place = Place::new("stdin", &config);
    let log = fs::File::create(place.0.join("log")).expect("a log");
    let mut child = place
        .command(&["run"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(log)
        .spawn()
        .expect("nq starts")
        .guarded();
    let mut input = child.stdin.take().expect("piped");
    let count = || {
        let (_, said) = place.said(&["count(it.t)", "out.db"]);
        said.trim().to_string()
    };
    input
        .write_all(format!("{}{}", row(1), row(2)).as_bytes())
        .expect("written");
    place.until("two rows", || count() == "2");
    input.write_all(b"not a row\n").expect("written");

    assert_eq!(ended(child), Some(1));
    let said = place.read("log");
    assert!(said.contains("cannot be read again"), "{said}");
    assert!(!said.contains("trying again"), "{said}");
    assert_eq!(count(), "2");
}

#[test]
fn rebuild_is_for_the_first_start() {
    let config = format!(
        "sources:
  orders: {{path: orders.ndjson, type: \"{ROWS}\"}}
state: state
views:
  v: {{query: orders, to: out.changes}}
"
    );
    let place = Place::new("rebuild", &config);
    place.write("orders.ndjson", &row(1));
    let child = place.start(&["run", "--rebuild"]);
    place.heard("up to date");
    fail_once(&place, "orders.ndjson");
    place.heard("v: back");
    place.add("orders.ndjson", &row(2));
    place.until("the second row", || {
        place.read("out.changes").contains("\"id\":2")
    });
    assert_eq!(interrupt(child), Some(0));
    // The whole value was set once: the start after the failure went on.
    let written = place.read("out.changes");
    assert_eq!(written.matches("\"set\"").count(), 1, "{written}");
}

#[test]
fn a_view_starts_again_by_the_file_as_it_was_read() {
    let config = format!(
        "sources:
  orders: {{path: orders.ndjson, type: \"{ROWS}\"}}
state: state
views:
  v: {{query: orders, to: out.ndjson}}
"
    );
    let place = Place::new("edited", &config);
    place.write("orders.ndjson", &row(1));
    let child = place.start(&["run"]);
    place.heard("up to date");
    let good = place.read("orders.ndjson");
    place.add("orders.ndjson", "bad\n");
    place.heard("trying again");
    place.write("nq.yaml", &config.replace("  v:", "  w:"));
    place.write("orders.ndjson", &good);
    place.add("orders.ndjson", &row(2));
    place.heard("v: back");
    assert_eq!(interrupt(child), Some(0), "{}", place.read("log"));
    assert_eq!(place.read("out.ndjson"), format!("{}{}", row(1), row(2)));
}

#[cfg(unix)]
#[test]
fn a_named_pipe_gives_every_row_and_ctrl_c_ends_the_run() {
    let config = format!(
        "sources:
  p: {{path: p.ndjson, type: \"{ROWS}\"}}
views:
  v: {{query: p, to: out.ndjson}}
"
    );
    let place = Place::new("pipe", &config);
    let pipe = place.0.join("p.ndjson");
    let made = Command::new("mkfifo").arg(&pipe).status().expect("mkfifo");
    assert!(made.success());
    // One run reads it whole.
    let writer = {
        let pipe = pipe.clone();
        thread::spawn(move || fs::write(pipe, format!("{}{}", row(1), row(2))))
    };
    let (code, said) = place.said(&["p", "p=p.ndjson", "-t", "ndjson"]);
    writer.join().expect("the writer").expect("written");
    assert_eq!((code, said), (Some(0), format!("{}{}", row(1), row(2))));

    // A followed one, while the pipe is held open.
    let child = place.start(&["run"]);
    let mut input = fs::OpenOptions::new()
        .write(true)
        .open(&pipe)
        .expect("the pipe");
    input
        .write_all(format!("{}{}", row(1), row(2)).as_bytes())
        .expect("written");
    place.until("both rows", || {
        place.read("out.ndjson").contains("\"id\":2")
    });
    interrupt(child);
    assert_eq!(place.read("out.ndjson"), format!("{}{}", row(1), row(2)));
    drop(input);
}

#[test]
fn a_view_whose_result_is_an_error_is_back_too() {
    let config = format!(
        "sources:
  orders: {{path: orders.ndjson, type: \"{ROWS}\"}}
state: state
views:
  v: {{query: \"group(orders, by: {{total}}).{{total, x: 100 // (count(value) - 1)}}\", to: out.changes}}
"
    );
    let place = Place::new("error_back", &config);
    place.write("orders.ndjson", &row(1));
    let child = place.start(&["run"]);
    place.heard("division by zero");
    fail_once(&place, "orders.ndjson");
    place.heard("v: back");
    let (_, status) = place.said(&["status"]);
    assert!(!status.contains("failing"), "{status}");
    interrupt(child);
}

#[test]
fn a_file_that_was_replaced_is_not_tried_again() {
    let config = format!(
        "sources:
  orders: {{path: orders.ndjson, type: \"{ROWS}\"}}
state: state
views:
  v: {{query: orders, to: out.ndjson}}
"
    );
    let place = Place::new("replaced", &config);
    place.write("orders.ndjson", &format!("{}{}", row(1), row(2)));
    let child = place.start(&["run"]);
    place.heard("up to date");
    place.write("orders.ndjson", &row(9));
    assert_eq!(ended(child), Some(1));
    let said = place.read("log");
    assert!(said.contains("--rebuild starts it over"), "{said}");
    assert!(!said.contains("trying again"), "{said}");
    let (code, said) = place.said(&["run", "--once"]);
    assert_eq!(code, Some(1), "{said}");
    assert!(said.contains("--rebuild starts it over"), "{said}");
    let (_, status) = place.said(&["status"]);
    assert!(!status.contains("behind behind"), "{status}");
    assert!(status.contains("the file is shorter"), "{status}");
}

#[test]
fn a_server_that_is_down_is_tried_again_and_each_view_has_its_own_word() {
    let config = format!(
        "sources:
  orders: {{path: orders.ndjson, type: \"{ROWS}\"}}
  others: {{path: others.ndjson, type: \"{ROWS}\"}}
state: state
views:
  a-b: {{query: orders, to: \"postgres://nql@localhost:54999/x?table=t\"}}
  a_b: {{query: others, to: y.ndjson}}
"
    );
    let place = Place::new("down", &config);
    place.write("orders.ndjson", &row(1));
    place.write("others.ndjson", &row(1));
    let child = place.start(&["run"]);
    place.heard("a-b: trying again");
    place.heard("a_b: 1 row, up to date");
    let (_, status) = place.said(&["status", "a_b"]);
    assert!(!status.contains("failing"), "{status}");
    let (_, status) = place.said(&["status", "a-b"]);
    assert!(status.contains("failing, and trying again"), "{status}");
    interrupt(child);
    // With nobody trying, it is not said that somebody is.
    let (_, status) = place.said(&["status", "a-b"]);
    assert!(status.contains("no nq run keeps it now"), "{status}");
}

/// Children left by a test that was killed find their directory gone.
#[test]
fn nothing_is_made_where_the_directory_is_gone() {
    let config = format!(
        "sources:
  orders: {{path: orders.ndjson, type: \"{ROWS}\"}}
state: state
views:
  v: {{query: orders, to: out.ndjson}}
"
    );
    let place = Place::new("gone", &config);
    place.write("orders.ndjson", &row(1));
    let child = place.start(&["run"]);
    place.heard("up to date");
    let said = fs::File::create(place.0.with_extension("log")).expect("a log");
    drop(said);
    fs::remove_dir_all(&place.0).expect("removed");
    ended(child);
    thread::sleep(Duration::from_millis(1500));
    assert!(!place.0.exists(), "made anew");
}
