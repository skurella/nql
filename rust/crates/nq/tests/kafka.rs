//! `nq run` keeping a topic, with a state, across runs. Needs a broker:
//! `NQL_TEST_KAFKA=localhost:9092`; without it the test passes unrun.

#![cfg(feature = "kafka")]

use std::fs;
use std::io::Write as _;
use std::path::Path;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn nq(directory: &Path, args: &[&str]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_nq"))
        .args(args)
        .current_dir(directory)
        .output()
        .expect("nq runs");
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{args:?}: {said}");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn views_of_topics_go_on_after_a_restart() {
    let Ok(broker) = std::env::var("NQL_TEST_KAFKA") else {
        eprintln!("NQL_TEST_KAFKA is not set: not run");
        return;
    };
    let unique = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let unique = unique.as_nanos();
    let directory = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("kafka-{unique}"));
    fs::create_dir_all(&directory).expect("a directory");
    let config = format!(
        "sources:\n  log: {{path: log.ndjson, type: \"struct(level: text)\"}}\n\
         views:\n\
         \x20 counts: {{query: 'group(log, by: {{level}}).{{level, n: count(value)}}', \
         to: \"kafka://{broker}/counts-{unique}\"}}\n\
         \x20 rows: {{query: 'log.{{level}}', to: \"kafka://{broker}/rows-{unique}\"}}\n\
         state: state\n"
    );
    fs::write(directory.join("nq.yaml"), config).expect("nq.yaml");
    let append = |levels: &[&str]| {
        let file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(directory.join("log.ndjson"));
        let mut file = file.expect("the log");
        for level in levels {
            writeln!(file, "{{\"level\":\"{level}\"}}").expect("a line");
        }
    };
    let held = |topic: &str| {
        let location = format!("kafka://{broker}/{topic}-{unique}");
        let rows = nq(&directory, &["it", &location, "-t", "ndjson"]);
        rows.lines().map(str::to_string).collect::<Vec<_>>()
    };

    append(&["info", "error"]);
    nq(&directory, &["run", "--once"]);
    append(&["info"]);
    nq(&directory, &["run", "--once"]);
    nq(&directory, &["run", "--once"]);
    // Each row once, and one record more for the count that changed.
    assert_eq!(held("rows").len(), 3);
    let counts = held("counts");
    assert_eq!(counts.len(), 3, "{counts:?}");
    assert_eq!(counts[2], r#"{"level":"info","n":2}"#);
}
