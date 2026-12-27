//! A record that cannot be read, under `nq run` as in a single run: an error
//! only where the result holds it; said once, what was given before stands,
//! `nq status` says so, and the run exits with the code for it.

mod guard;

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use guard::{Guard, Guarded};

const NQ: &str = env!("CARGO_BIN_EXE_nq");

const CANNOT: &str = "c.ndjson:2: at: cannot cast 5 to timestamp";

fn nq(directory: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(NQ);
    command
        .args(args)
        .current_dir(directory)
        .stdin(Stdio::null());
    command
}

fn run(directory: &Path, args: &[&str]) -> Output {
    nq(directory, args).output().expect("nq runs")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn directory(name: &str) -> PathBuf {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("errors_held")
        .join(name);
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).expect("a directory");
    let config = "sources:
  c: {path: c.ndjson, type: \"struct(id: int, at: timestamp)\"}
state: .nq/state
views:
  held: {query: 'c.{id, at}', to: held.ndjson}
  other: {query: 'c.{id}', to: other.ndjson}
";
    fs::write(path.join("nq.yaml"), config).expect("nq.yaml");
    add(&path, "{\"id\":1,\"at\":\"2026-01-01T00:00:00Z\"}");
    path
}

fn add(directory: &Path, line: &str) {
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(directory.join("c.ndjson"))
        .expect("the input");
    writeln!(file, "{line}").expect("written");
}

fn until(what: &str, holds: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while !holds() {
        assert!(Instant::now() < deadline, "{what}");
        thread::sleep(Duration::from_millis(50));
    }
}

fn read(directory: &Path, name: &str) -> String {
    fs::read_to_string(directory.join(name)).unwrap_or_default()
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

#[test]
fn a_single_run_fails_only_where_the_result_holds_the_error() {
    let directory = directory("single");
    add(&directory, "{\"id\":2,\"at\":5}");

    let output = run(&directory, &["c.{id}", "-t", "ndjson"]);
    assert!(output.status.success());
    assert_eq!(text(&output.stdout), "{\"id\":1}\n{\"id\":2}\n");
    assert_eq!(text(&output.stderr), "");

    let output = run(&directory, &["c.{id, at}", "-t", "ndjson"]);
    assert_eq!(output.status.code(), Some(3));
    assert_eq!(text(&output.stderr), format!("error: {CANNOT}\n"));
}

#[test]
fn a_view_fails_where_a_single_run_would() {
    let directory = directory("views");
    let mut child = start(&directory);
    until("up to date", || {
        read(&directory, "log").matches("up to date").count() == 2
    });
    add(&directory, "{\"id\":2,\"at\":5}");
    until("the error", || read(&directory, "log").contains(CANNOT));
    add(&directory, "{\"id\":3,\"at\":\"2026-01-01T00:00:02Z\"}");
    until("the other view goes on", || {
        read(&directory, "other.ndjson").contains("\"id\":3")
    });
    let held = "{\"id\":1,\"at\":\"2026-01-01T00:00:00Z\"}\n";
    assert_eq!(read(&directory, "held.ndjson"), held);

    let status = run(&directory, &["status", "held"]);
    let said = text(&status.stdout);
    assert!(said.contains(&format!("error: {CANNOT}")), "{said}");
    let status = run(&directory, &["status", "other"]);
    assert!(!text(&status.stdout).contains("error"));

    let interrupted = Command::new("kill")
        .args(["-INT", &child.id().to_string()])
        .status()
        .expect("kill runs");
    assert!(interrupted.success());
    let code = child.wait().expect("ended").code();
    let said = read(&directory, "log");
    assert_eq!(code, Some(3), "{said}");
    assert_eq!(said.matches(CANNOT).count(), 1, "{said}");

    // Started again from the state, and run to the end of what there is.
    let output = run(&directory, &["run", "--once"]);
    let said = text(&output.stderr);
    assert_eq!(output.status.code(), Some(3), "{said}");
    assert_eq!(said.matches(CANNOT).count(), 1, "{said}");
    assert_eq!(read(&directory, "held.ndjson"), held);
}
