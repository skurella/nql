//! `nq run` stopped with Ctrl-C again and again while rows come and are held
//! back by `every:`: none is lost.

use std::fs;
use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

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
        let mut child = nq(&directory, &["run"]).spawn().expect("nq starts");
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
