//! `nq run` stopped with Ctrl-C again and again while rows come and are held
//! back by `every:`: none is lost.

mod guard;

use std::fs;
use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use guard::Guarded;

const NQ: &str = env!("CARGO_BIN_EXE_nq");

fn nq(directory: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(NQ);
    command
        .args(args)
        .current_dir(directory)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command
}

#[test]
fn ctrl_c_while_rows_are_held_back_loses_none() {
    let directory = Path::new(env!("CARGO_TARGET_TMPDIR")).join("interrupted");
    let _ = fs::remove_dir_all(&directory);
    fs::create_dir_all(&directory).expect("a directory");
    let config = "sources:
  orders: {path: orders.ndjson, type: \"struct(id: int)\"}
state: state
views:
  all: {query: orders, to: out.ndjson, every: 300ms}
";
    fs::write(directory.join("nq.yaml"), config).expect("nq.yaml");
    let mut input = fs::File::create(directory.join("orders.ndjson")).expect("the input");

    let done = Arc::new(AtomicBool::new(false));
    let stop = done.clone();
    let writer = thread::spawn(move || {
        let mut id = 0;
        while !stop.load(Ordering::Relaxed) {
            id += 1;
            writeln!(input, "{{\"id\":{id}}}").expect("written");
            thread::sleep(Duration::from_micros(200));
        }
    });
    for round in 0..12 {
        let mut child = nq(&directory, &["run"])
            .spawn()
            .expect("nq starts")
            .guarded();
        thread::sleep(Duration::from_millis(150 + 37 * (round % 5)));
        let interrupted = Command::new("kill")
            .args(["-INT", &child.id().to_string()])
            .status()
            .expect("kill runs");
        assert!(interrupted.success());
        child.wait().expect("ended");
    }
    done.store(true, Ordering::Relaxed);
    writer.join().expect("the writer");

    let status = nq(&directory, &["run", "--once"]).status().expect("nq");
    assert!(status.success());
    let read = |name: &str| fs::read_to_string(directory.join(name)).expect(name);
    let (written, kept) = (read("orders.ndjson"), read("out.ndjson"));
    let first = written.lines().zip(kept.lines()).find(|(a, b)| a != b);
    let counts = (written.lines().count(), kept.lines().count());
    assert!(written == kept, "{counts:?}, first difference: {first:?}");
}

/// A bad line fails the view after good ones that are still held back; the
/// line is put right while `nq run` goes on, and the view starts again.
#[test]
fn a_view_that_starts_again_loses_none() {
    let directory = Path::new(env!("CARGO_TARGET_TMPDIR")).join("started_again");
    let _ = fs::remove_dir_all(&directory);
    fs::create_dir_all(&directory).expect("a directory");
    let config = "sources:
  orders: {path: orders.ndjson, type: \"struct(id: int, total: int)\"}
state: state
views:
  all: {query: orders, to: out.ndjson, every: 1h}
";
    fs::write(directory.join("nq.yaml"), config).expect("nq.yaml");
    let path = directory.join("orders.ndjson");
    let row = |id: u32| format!("{{\"id\":{id},\"total\":1}}\n");
    let first: String = (1..=10).map(row).collect();
    fs::write(&path, &first).expect("the input");

    let log = fs::File::create(directory.join("log")).expect("a log");
    let mut child = nq(&directory, &["run"])
        .stderr(log)
        .spawn()
        .expect("nq starts")
        .guarded();
    let said = || fs::read_to_string(directory.join("log")).unwrap_or_default();
    let until = |what: &str| {
        let deadline = Instant::now() + Duration::from_secs(60);
        while !said().contains(what) {
            assert!(Instant::now() < deadline, "no '{what}' in {}", said());
            thread::sleep(Duration::from_millis(20));
        }
    };
    until("up to date");

    // Good rows and a bad one in one write, so that they are read together.
    let good: String = (11..=3000).map(row).collect();
    let bad = "{\"id\":3001,\"total\":x}\n";
    let mut input = fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .expect("the input");
    input
        .write_all(format!("{good}{bad}").as_bytes())
        .expect("written");
    until("trying again");
    let whole: String = (1..=3001).map(row).collect();
    fs::write(&path, &whole).expect("put right");
    until("back");

    let interrupted = Command::new("kill")
        .args(["-INT", &child.id().to_string()])
        .status()
        .expect("kill runs");
    assert!(interrupted.success());
    child.wait().expect("ended");
    let kept = fs::read_to_string(directory.join("out.ndjson")).expect("the result");
    let counts = (whole.lines().count(), kept.lines().count());
    assert!(whole == kept, "{counts:?}: {}", said());
}
