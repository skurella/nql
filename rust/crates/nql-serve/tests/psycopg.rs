//! With psycopg 3: `psycopg_checks.py`, run by the Python of `NQL_PYTHON`, else
//! `/var/tmp/pyv/bin/python`, else `python3`. Skipped where none imports
//! psycopg.

mod common;

use std::process::{Command, Stdio};

use common::start_with;
use nql_serve::ServeOptions;

fn python() -> Option<String> {
    let named = std::env::var("NQL_PYTHON").ok();
    let candidates = named
        .into_iter()
        .chain(["/var/tmp/pyv/bin/python", "python3"].map(str::to_string));
    candidates.into_iter().find(|python| {
        Command::new(python)
            .args(["-c", "import psycopg"])
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    })
}

#[test]
fn psycopg_reads_it() {
    let Some(python) = python() else {
        eprintln!("skipped: no psycopg");
        return;
    };
    let server = start_with(
        20_000,
        ServeOptions {
            password: Some("secret".into()),
            ..ServeOptions::default()
        },
    );
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/psycopg_checks.py");
    let output = Command::new(python)
        .args([script, &server.address.port().to_string()])
        .output()
        .expect("python runs");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}
