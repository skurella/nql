//! A row without a readable event time is set aside: in a single run, in a
//! followed one, and alike in both.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const ROWS: &str = r#"{"id":1,"ts":"2026-03-01T10:00:00Z","n":1}
{"id":2,"ts":null,"n":2}
{"id":3,"n":3}
{"id":4,"ts":1772359200,"n":4}
{"id":5,"ts":"tomorrow","n":5}
{"id":6,"ts":"2026-03-01T10:01:00Z","n":"six"}
"#;

const SAID: &str = "events: set aside 4 rows without an event time";

fn directory(name: &str) -> PathBuf {
    let directory = std::env::temp_dir().join(format!("nq-time-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir_all(&directory).unwrap();
    directory
}

fn nq(directory: &Path, arguments: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_nq"))
        .args(arguments)
        .current_dir(directory)
        .output()
        .unwrap()
}

fn said(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// The ids a single run and a followed view give, which agree, with what is
/// said and written as late.
fn both(directory: &Path) -> (String, String) {
    // Each starts a `late` file of its own.
    let run = |arguments: &[&str]| {
        let _ = std::fs::remove_file(directory.join("late.ndjson"));
        let output = nq(directory, arguments);
        assert!(output.status.success(), "{output:?}");
        let late = std::fs::read_to_string(directory.join("late.ndjson")).unwrap_or_default();
        let aside: Vec<String> = said(&output.stderr)
            .lines()
            .filter(|line| line.contains("set aside"))
            .map(str::to_string)
            .collect();
        (said(&output.stdout), aside, late)
    };
    let once = run(&["ids", "--config", "nq.yaml", "-t", "ndjson"]);
    let followed = run(&["run", "ids", "--once", "--config", "nq.yaml"]);
    let kept = std::fs::read_to_string(directory.join("ids.ndjson")).unwrap();
    assert_eq!(once.0, kept);
    assert_eq!((&once.1, &once.2), (&followed.1, &followed.2));
    (once.0, once.1.join("\n") + "\n" + &once.2)
}

/// The source `events`, `path` of rows of `ROW`, with `facts`, and the view
/// `ids` of them.
fn configure(directory: &Path, path: &str, facts: &str, more: &str) {
    let config = format!(
        "sources:\n  events: {{path: {path}, \
         type: \"struct(id: int, ts: timestamp, n: int)\", {facts}}}\n\
         queries: {{ids: events.id}}\nviews: {{ids: {{to: ids.ndjson}}}}\n{more}"
    );
    std::fs::write(directory.join("nq.yaml"), config).unwrap();
}

#[test]
fn a_row_without_an_event_time_is_set_aside() {
    let directory = directory("aside");
    std::fs::write(directory.join("events.ndjson"), ROWS).unwrap();
    for facts in [
        "event_time: ts",
        "event_time: ts, late: late.ndjson",
        "event_time: ts, lateness: 1h, late: late.ndjson, unique: id",
    ] {
        configure(&directory, "events.ndjson", facts, "");
        // The other bad field of row 6 is for a query that reads it.
        let (rows, said) = both(&directory);
        assert_eq!(rows, "1\n6\n", "{facts}: {said}");
        assert!(said.contains(SAID), "{facts}: {said}");
        if facts.contains("late.ndjson") {
            for id in 2..=5 {
                assert!(said.contains(&format!("\"id\": {id}")), "{facts}: {said}");
            }
            assert!(!said.contains("\"id\": 6"), "{facts}: {said}");
        }
        let output = nq(&directory, &["events.n", "--config", "nq.yaml"]);
        assert!(!output.status.success(), "row 6 is the query's: {output:?}");
    }
}

/// A CSV file whose columns have types reads its times as NDJSON does.
#[test]
fn a_typed_csv_file_has_an_event_time() {
    let directory = directory("csv");
    let rows = "id,ts,n\n1,2026-03-01T10:00:00Z,1\n2,,2\n3,1772359200,3\n4,tomorrow,4\n\
                \n5,2026-03-01 10:01:00,six\n6,2026-03-01T09:00:00Z,6\n";
    std::fs::write(directory.join("events.csv"), rows).unwrap();
    let facts = "event_time: ts, lateness: 1m, late: late.ndjson";
    configure(&directory, "events.csv", facts, "");
    let (ids, said) = both(&directory);
    assert_eq!(ids, "1\n5\n", "{said}");
    let counts = "events: set aside 1 row late, 3 rows without an event time";
    assert!(said.contains(counts), "{said}");
    // Each row set aside is named by its line, followed too.
    assert!(said.contains("events.csv:4: ts: "), "{said}");
    let output = nq(&directory, &["events.ts.(date(it))", "--config", "nq.yaml"]);
    assert!(output.status.success(), "{output:?}");
}

/// Without `type:` nothing is guessed to be a time.
#[test]
fn an_untyped_csv_file_has_no_event_time() {
    let directory = directory("untyped");
    std::fs::write(directory.join("events.csv"), "id,ts\n1,2026-03-01\n").unwrap();
    let config = "sources:\n  events: {path: events.csv, event_time: ts}\n";
    std::fs::write(directory.join("nq.yaml"), config).unwrap();
    let output = nq(&directory, &["events.id", "--config", "nq.yaml"]);
    let error = said(&output.stderr);
    assert!(error.contains("must be a date or a timestamp"), "{error}");
}

/// `nq status` counts what was set aside over every run of a state.
#[test]
fn the_state_counts_the_rows_set_aside() {
    let directory = directory("status");
    let append = |rows: &str| {
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(directory.join("events.csv"))
            .unwrap();
        file.write_all(rows.as_bytes()).unwrap();
    };
    let ran = |arguments: &[&str]| {
        let output = nq(&directory, arguments);
        assert!(output.status.success(), "{output:?}");
        (said(&output.stdout), said(&output.stderr))
    };
    append("id,ts,n\n1,2026-03-01T10:00:00Z,1\n2,,2\n");
    let facts = "event_time: ts, unique: id";
    configure(&directory, "events.csv", facts, "state: state\n");
    ran(&["run", "ids", "--once", "--config", "nq.yaml"]);
    let (status, _) = ran(&["status", "--config", "nq.yaml"]);
    let counts = "set aside 1 row without an event time\n";
    assert!(status.contains(counts), "{status}");

    append("1,2026-03-01T10:00:00Z,1\n3,,3\n4,later,4\n");
    // A run says what it set aside itself; the state, all there was.
    let (_, run) = ran(&["run", "ids", "--once", "--config", "nq.yaml"]);
    let new = "events: set aside 2 rows without an event time, 1 row seen before";
    assert!(run.contains(new), "{run}");
    let (status, _) = ran(&["status", "--config", "nq.yaml"]);
    let counts = "set aside 3 rows without an event time, 1 row seen before\n";
    assert!(status.contains(counts), "{status}");
}
