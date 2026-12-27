//! What a saved state belongs to: a view that reads something else is refused,
//! however little its text says so; one that is only written differently goes
//! on. A state of another format is refused.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const NQ: &str = env!("CARGO_BIN_EXE_nq");

fn run(directory: &Path, args: &[&str]) -> Output {
    Command::new(NQ)
        .args(args)
        .current_dir(directory)
        .stdin(Stdio::null())
        .output()
        .expect("nq runs")
}

/// Runs the views once; what was said, where it failed.
fn once(directory: &Path) -> Result<(), String> {
    let output = run(directory, &["run", "--once"]);
    match output.status.success() {
        true => Ok(()),
        false => Err(String::from_utf8_lossy(&output.stderr).into_owned()),
    }
}

struct Config {
    query: &'static str,
    source: &'static str,
    leads_to: &'static str,
    archived: &'static str,
}

const FIRST: Config = Config {
    query: "people.{id, names: pets.name}",
    source: "{path: people.ndjson, type: \"struct(id: int)\"}",
    leads_to: "pets",
    archived: "{path: archived.ndjson, type: \"struct(owner: int, name: text)\"}",
};

fn configure(directory: &Path, config: &Config) {
    let Config {
        query,
        source,
        leads_to,
        archived,
    } = config;
    let text = format!(
        "sources:
  people: {source}
  pets: {{path: pets.ndjson, type: \"struct(owner: int, name: text)\"}}
  archived: {archived}
links:
  people.pets: {{to: {leads_to}, on: {{id: owner}}}}
state: state
views:
  v: {{query: '{query}', to: out.ndjson}}
"
    );
    fs::write(directory.join("nq.yaml"), text).expect("nq.yaml");
}

fn directory(name: &str) -> PathBuf {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("state_identity")
        .join(name);
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).expect("a directory");
    let write = |file: &str, text: &str| fs::write(path.join(file), text).expect("a file");
    write("people.ndjson", "{\"id\":1}\n");
    // The two hold the same at first, so that only what is said of them differs.
    write("pets.ndjson", "{\"owner\":1,\"name\":\"rex\"}\n");
    write("archived.ndjson", "{\"owner\":1,\"name\":\"rex\"}\n");
    configure(&path, &FIRST);
    once(&path).expect("the first run");
    path
}

#[test]
fn a_view_that_is_written_differently_goes_on() {
    let directory = directory("spelling");
    for config in [
        Config {
            query: "people.{id,  names: pets.name}\n",
            ..FIRST
        },
        Config {
            query: "(people).{id, names: pets.name}",
            ..FIRST
        },
        Config {
            source: "{type: \"struct( id:int )\", path: ./people.ndjson}",
            ..FIRST
        },
    ] {
        configure(&directory, &config);
        assert_eq!(once(&directory), Ok(()));
    }
}

#[test]
fn a_view_that_reads_something_else_is_refused() {
    let directory = directory("else");
    for config in [
        Config {
            query: "people.{id, others: pets.name}",
            ..FIRST
        },
        Config {
            leads_to: "archived",
            ..FIRST
        },
        Config {
            source: "{path: people.ndjson, type: \"struct(id: int)\", unique: id}",
            ..FIRST
        },
    ] {
        configure(&directory, &config);
        let said = once(&directory).expect_err("refused");
        assert!(said.contains("belongs to another view"), "{said}");
        assert!(said.contains("--rebuild"), "{said}");
    }
    // An option of a source that only the link leads to.
    let led = Config {
        leads_to: "archived",
        ..FIRST
    };
    configure(&directory, &led);
    let output = run(&directory, &["run", "--once", "--rebuild"]);
    assert!(output.status.success());
    let archived =
        "{path: archived.ndjson, type: \"struct(owner: int, name: text)\", unique: name}";
    configure(&directory, &Config { archived, ..led });
    let said = once(&directory).expect_err("refused");
    assert!(said.contains("source 'archived'"), "{said}");
}

#[test]
fn a_state_of_another_format_is_refused() {
    let directory = directory("format");
    let database = rusqlite::Connection::open(directory.join("state/v.db")).expect("the state");
    let changed = database
        .execute(
            "UPDATE state SET value = zeroblob(length(value)) WHERE node = 'view'",
            [],
        )
        .expect("changed");
    assert_eq!(changed, 1);
    drop(database);

    let said = once(&directory).expect_err("refused");
    assert!(said.contains("another version of nql"), "{said}");
    assert!(said.contains("--rebuild starts it over"), "{said}");
}

/// What cannot change the result is not refused: where rows set aside are
/// written, a length of time spelled otherwise, a link that no query follows,
/// the directory moved.
#[test]
fn what_cannot_change_the_result_goes_on() {
    let base = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("state_identity")
        .join("harmless");
    let _ = fs::remove_dir_all(&base);
    let first = base.join("here");
    fs::create_dir_all(&first).expect("a directory");
    let config = |late: &str, lateness: &str| {
        format!(
            "sources:
  orders: {{path: orders.ndjson, type: \"struct(id: int, n: int, ts: timestamp)\", event_time: ts, lateness: {lateness}, late: {late}}}
  other: {{path: other.ndjson, type: \"struct(id: int)\"}}
state: state
views:
  v: {{query: \"orders.{{id, n}}\", to: out.ndjson}}
"
        )
    };
    let write = |text: String| fs::write(first.join("nq.yaml"), text).expect("nq.yaml");
    let row = "{\"id\":1,\"n\":2,\"ts\":\"2026-01-01T00:00:00Z\"}\n";
    fs::write(first.join("orders.ndjson"), row).expect("rows");
    fs::write(first.join("other.ndjson"), "").expect("rows");
    write(config("late.ndjson", "1h"));
    assert_eq!(once(&first), Ok(()));
    write(config("aside.ndjson", "1h"));
    assert_eq!(once(&first), Ok(()), "late:");
    write(config("aside.ndjson", "\"60 minutes\""));
    assert_eq!(once(&first), Ok(()), "lateness");
    let linked = config("aside.ndjson", "\"60 minutes\"")
        + "links:\n  other.n: {to: orders, on: {id: id}}\n";
    write(linked);
    assert_eq!(once(&first), Ok(()), "a link");
    let moved = base.join("there");
    fs::rename(&first, &moved).expect("moved");
    assert_eq!(once(&moved), Ok(()), "moved");
}
