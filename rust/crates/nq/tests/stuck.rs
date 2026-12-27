//! What a view waits for without end does not keep Ctrl-C from ending it.

mod guard;

use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use guard::Guarded;

const NQ: &str = env!("CARGO_BIN_EXE_nq");

#[cfg(unix)]
#[test]
fn ctrl_c_ends_a_view_of_a_named_pipe_that_nothing_writes() {
    let directory = Path::new(env!("CARGO_TARGET_TMPDIR")).join("stuck_pipe");
    let _ = fs::remove_dir_all(&directory);
    fs::create_dir_all(&directory).expect("a directory");
    let made = Command::new("mkfifo")
        .arg(directory.join("rows.ndjson"))
        .status()
        .expect("mkfifo runs");
    assert!(made.success());
    let config = "sources:
  rows: {path: rows.ndjson, type: \"struct(id: int)\"}
views:
  all: {query: rows, to: out.ndjson}
";
    fs::write(directory.join("nq.yaml"), config).expect("nq.yaml");

    let mut child = Command::new(NQ)
        .args(["run"])
        .current_dir(&directory)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("nq starts")
        .guarded();
    thread::sleep(Duration::from_secs(1));
    assert!(child.try_wait().expect("a child").is_none());
    let interrupted = Command::new("kill")
        .args(["-INT", &child.id().to_string()])
        .status()
        .expect("kill runs");
    assert!(interrupted.success());
    let deadline = Instant::now() + Duration::from_secs(20);
    while child.try_wait().expect("a child").is_none() {
        if Instant::now() > deadline {
            child.kill().expect("killed");
            panic!("Ctrl-C did not end it");
        }
        thread::sleep(Duration::from_millis(20));
    }
}

#[cfg(unix)]
#[test]
fn a_locked_table_is_said_and_ctrl_c_ends_the_wait() {
    let Ok(url) = std::env::var("NQL_TEST_POSTGRES") else {
        println!("skipped: NQL_TEST_POSTGRES is not set");
        return;
    };
    let directory = Path::new(env!("CARGO_TARGET_TMPDIR")).join("stuck_table");
    let _ = fs::remove_dir_all(&directory);
    fs::create_dir_all(&directory).expect("a directory");
    let table = format!("nq_stuck_{}", std::process::id());
    fs::write(directory.join("rows.ndjson"), "{\"id\":1}\n").expect("the input");
    let config = format!(
        "sources:
  rows: {{path: rows.ndjson, type: \"struct(id: int)\"}}
views:
  all: {{query: rows, to: \"{url}?table={table}\"}}
"
    );
    fs::write(directory.join("nq.yaml"), config).expect("nq.yaml");
    let once = Command::new(NQ)
        .args(["run", "--once"])
        .current_dir(&directory)
        .stdin(Stdio::null())
        .output()
        .expect("nq runs");
    assert!(once.status.success(), "{once:?}");

    // Someone else holds the table.
    let mut client = postgres::Client::connect(&url, postgres::NoTls).expect("the server");
    let mut transaction = client.transaction().expect("a transaction");
    transaction
        .batch_execute(&format!("LOCK TABLE {table}"))
        .expect("locked");
    let log = fs::File::create(directory.join("log")).expect("a log");
    let mut child = Command::new(NQ)
        .args(["run"])
        .current_dir(&directory)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(log)
        .spawn()
        .expect("nq starts")
        .guarded();
    let said = || fs::read_to_string(directory.join("log")).unwrap_or_default();
    let deadline = Instant::now() + Duration::from_secs(60);
    while !said().contains("trying again") {
        assert!(Instant::now() < deadline, "not said: {}", said());
        thread::sleep(Duration::from_millis(50));
    }
    let interrupted = Command::new("kill")
        .args(["-INT", &child.id().to_string()])
        .status()
        .expect("kill runs");
    assert!(interrupted.success());
    let deadline = Instant::now() + Duration::from_secs(20);
    while child.try_wait().expect("a child").is_none() {
        if Instant::now() > deadline {
            child.kill().expect("killed");
            panic!("Ctrl-C did not end it: {}", said());
        }
        thread::sleep(Duration::from_millis(20));
    }
    transaction.rollback().expect("rolled back");
    client
        .batch_execute(&format!("DROP TABLE {table}"))
        .expect("dropped");
}
