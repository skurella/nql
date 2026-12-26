//! With the real `psql`. Skipped where there is none.

mod common;

use std::net::SocketAddr;
use std::process::{Command, Stdio};

use common::{start, start_with};
use nql_serve::ServeOptions;

fn there_is_psql() -> bool {
    let found = Command::new("psql")
        .arg("--version")
        .stdout(Stdio::null())
        .status()
        .is_ok_and(|status| status.success());
    if !found {
        eprintln!("skipped: no psql");
    }
    found
}

/// What `psql -c query` prints: standard output, then standard error.
fn psql(address: SocketAddr, password: &str, query: &str) -> (String, String) {
    let output = Command::new("psql")
        .args(["-X", "-h", "127.0.0.1", "-U", "tester", "-d", "nql"])
        .args(["-p", &address.port().to_string(), "-c", query])
        .env("PGPASSWORD", password)
        .env("PGCONNECT_TIMEOUT", "20")
        .output()
        .expect("psql runs");
    (
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

#[test]
fn rows_and_columns() {
    if !there_is_psql() {
        return;
    }
    let server = start(100);
    let ask = |query: &str| {
        let (out, error) = psql(server.address, "", query);
        assert_eq!(error, "", "{query}");
        out
    };
    let out = ask("commits;");
    for part in [
        "sha |",
        "| -7 |",
        "   0.1 |",
        "| t ",
        "2024-01-02 03:04:05.5+00",
        "1999-12-31",
        "\\x00ff10",
        "-12345.67",
        r#"["a","b \"c\""]"#,
        r#"{"name":"Ada"}"#,
        "(2 rows)",
    ] {
        assert!(out.contains(part), "{part} in\n{out}");
    }
    assert!(ask("commits.sha").contains(" value \n"));
    assert!(ask("shas").contains(" def\n"));
    assert!(ask("{a: 1, b: [{c: 2}]}").contains(r#" 1 | [{"c":2}]"#));
    assert!(ask("1 + 1").contains("     2\n(1 row)"));
    assert!(ask("big[n < 0]").contains("(0 rows)"));
    assert!(ask("commits[9]").contains("(1 row)"));
}

#[test]
fn errors_point_at_the_query() {
    if !there_is_psql() {
        return;
    }
    let server = start(10);
    let (_, error) = psql(server.address, "", "commits.{sha, nope}");
    assert!(
        error.contains("LINE 1: commits.{sha, nope}\n                      ^"),
        "{error}"
    );
    let (_, error) = psql(server.address, "", "SELECT * FROM commits");
    assert!(error.contains("this server speaks NQL, not SQL"), "{error}");
    assert!(error.contains("such as: amounts[:5]"), "{error}");
    let (_, error) = psql(server.address, "", "broken");
    assert!(error.contains("the disk caught fire"), "{error}");
}

#[test]
fn what_clients_send_by_themselves() {
    if !there_is_psql() {
        return;
    }
    let server = start(10);
    for (statement, shows) in [
        ("BEGIN", "BEGIN"),
        ("SET extra_float_digits = 3", "SET"),
        ("SET a = 1; SET b = 'x';", "SET"),
        ("commit;", "COMMIT"),
        ("ROLLBACK", "ROLLBACK"),
        ("DISCARD ALL", "DISCARD ALL"),
        ("SELECT 1", "?column?"),
        ("select version()", "PostgreSQL 16.0"),
        ("SELECT pg_catalog.current_schema()", "public"),
        ("show standard_conforming_strings", " on\n"),
        ("SHOW TRANSACTION ISOLATION LEVEL", "read committed"),
        ("\\dt", "public | big     | table | nql"),
        ("\\dt com*", "(1 row)"),
        ("\\d", "public | commits | table | nql"),
    ] {
        let (out, error) = psql(server.address, "", statement);
        assert_eq!(error, "", "{statement}");
        assert!(out.contains(shows), "{statement}:\n{out}");
    }
}

#[test]
fn tables_are_described() {
    if !there_is_psql() {
        return;
    }
    let server = start(10);
    let ask = |query: &str| {
        let (out, error) = psql(server.address, "", query);
        assert_eq!(error, "", "{query}");
        out
    };
    let out = ask("\\d commits");
    for part in [
        "Table \"public.commits\"",
        " sha    | text ",
        "| not null |",
        "timestamp with time zone",
        "numeric(10,2)",
        " tags   | jsonb",
    ] {
        assert!(out.contains(part), "{part} in\n{out}");
    }
    assert!(ask("\\d amounts").contains(" value  | numeric "));
    let (out, error) = psql(server.address, "", "\\d nothing");
    assert!(error.contains("Did not find any relation"), "{out}{error}");

    let out = ask("SELECT table_schema, table_name FROM information_schema.tables \
         WHERE table_schema NOT IN ('pg_catalog', 'information_schema') ORDER BY table_schema, table_name;");
    assert!(out.contains(" public       | big\n"), "{out}");
    let out = ask("select column_name, data_type, is_nullable as \"null\" \
         from information_schema.columns where table_name = 'big' and table_schema = 'public'");
    assert!(out.contains(" n           | bigint    | NO"), "{out}");
    assert!(out.contains("(2 rows)"), "{out}");
    // What is not understood is not answered.
    for query in [
        "select * from information_schema.tables where table_name like 'b%'",
        "select * from information_schema.tables limit 1",
    ] {
        let (_, error) = psql(server.address, "", query);
        assert!(error.contains("catalog query"), "{query}: {error}");
    }
}

#[test]
fn a_password_is_asked_for() {
    if !there_is_psql() {
        return;
    }
    let server = start_with(
        10,
        ServeOptions {
            password: Some("open sésame".into()),
            ..ServeOptions::default()
        },
    );
    let (out, error) = psql(server.address, "open sésame", "[1, 2]");
    assert_eq!(error, "");
    assert!(out.contains("(2 rows)"), "{out}");
    let (_, error) = psql(server.address, "open sesame", "[1, 2]");
    assert!(error.contains("password authentication failed"), "{error}");
}
