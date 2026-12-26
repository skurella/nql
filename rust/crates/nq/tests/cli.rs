//! What the command does around a query: inputs, the configuration, exit codes.

use std::fs;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};

/// A temporary directory with `files`, removed when dropped.
struct Directory(PathBuf);

impl Directory {
    fn new(name: &str, files: &[(&str, &str)]) -> Directory {
        let path = std::env::temp_dir().join(format!("nq-cli-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("a temporary directory");
        for (file, text) in files {
            fs::write(path.join(file), text).expect("a file");
        }
        Directory(path)
    }

    /// The exit code, standard output and standard error of `nq arguments`.
    fn nq(&self, arguments: &[&str], input: &str) -> (i32, String, String) {
        let mut child = Command::new(env!("CARGO_BIN_EXE_nq"))
            .args(arguments)
            .current_dir(&self.0)
            .env_remove("NQ_PASSWORD")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("nq runs");
        let mut stdin = child.stdin.take().expect("piped");
        // It may end without reading.
        let _ = stdin.write_all(input.as_bytes());
        drop(stdin);
        let output = child.wait_with_output().expect("nq ends");
        (
            output.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&output.stdout).into_owned(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        )
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn standard_input_is_it_where_there_is_no_input() {
    let directory = Directory::new("stdin", &[]);
    let (code, out, _) = directory.nq(&["it.a"], "{\"a\": 1}");
    assert_eq!((code, out.as_str()), (0, "1\n"));
    // An object's fields are names.
    let (_, out, _) = directory.nq(&["a"], "{\"a\": 2}");
    assert_eq!(out, "2\n");
    let (_, out, _) = directory.nq(&["sum(it.n)", "csv:-"], "n\n1\n2\n");
    assert_eq!(out, "3\n");
}

#[test]
fn standard_input_is_read_only_where_a_query_needs_it() {
    let configuration = "sources:\n  good: a.json\n";
    let directory = Directory::new("piped", &[("nq.yaml", configuration), ("a.json", "[1]")]);
    // Beside a configuration, only a root `it` reads it.
    let (_, out, _) = directory.nq(&["it.a"], "{\"a\": 1}");
    assert_eq!(out, "1\n");
    let (code, _, err) = directory.nq(&["a"], "{\"a\": 1}");
    assert_eq!(code, 2);
    assert!(err.contains("standard input is read as it"), "{err}");
    // A pipe nobody closes: a step's `it` does not read it.
    let mut child = Command::new(env!("CARGO_BIN_EXE_nq"))
        .args(["[1, 2].(it)"])
        .current_dir(&directory.0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("nq runs");
    let held = child.stdin.take();
    let mut out = String::new();
    let mut stdout = child.stdout.take().expect("piped");
    stdout.read_to_string(&mut out).expect("it ends");
    assert_eq!(out, "[1, 2]\n");
    child.wait().expect("nq ends");
    drop(held);
}

#[test]
fn queries_that_name_each_other_are_an_error() {
    let directory = Directory::new("cycle", &[("nq.yaml", "queries:\n  a: b\n  b: a\n")]);
    let (code, _, err) = directory.nq(&["a"], "");
    assert_eq!(code, 2);
    assert!(err.contains("refers to itself"), "{err}");
}

#[test]
fn a_password_is_not_shown() {
    let directory = Directory::new("secret", &[]);
    for arguments in [
        &["1", "-o", "mysql://u:hunter2@h/db"][..],
        &["it", "mysql://u:hunter2@h/db"],
        &["mysql://u:hunter2@h/db"],
        &["1", "-o", "postgres://u:hunter2@h/db"],
    ] {
        let (code, out, err) = directory.nq(arguments, "");
        assert_ne!(code, 0, "{arguments:?}");
        assert!(
            !format!("{out}{err}").contains("hunter2"),
            "{arguments:?}: {err}"
        );
    }
}

#[test]
fn a_location_alone_is_shown() {
    let directory = Directory::new("lone", &[("a.json", "[1, 2]")]);
    let (code, out, err) = directory.nq(&["a.json"], "");
    assert_eq!((code, out.as_str()), (0, "[1, 2]\n"), "{err}");
}

#[test]
fn a_link_may_lead_to_a_named_query() {
    let configuration = "sources:\n  a: {path: a.json, infer: true}\n\
                         queries:\n  big: (a.{id})[id > 1]\n\
                         links:\n  a.after: {to: big, on: {next: id}, one: true}\n";
    let rows = "[{\"id\": 1, \"next\": 2}, {\"id\": 2, \"next\": 1}]";
    let directory = Directory::new(
        "query-link",
        &[("nq.yaml", configuration), ("a.json", rows)],
    );
    let (code, out, err) = directory.nq(&["a.{id, n: after.id ?? 0}"], "");
    assert_eq!(code, 0, "{err}");
    assert_eq!(out, "[{\"id\": 1, \"n\": 2}, {\"id\": 2, \"n\": 0}]\n");
}

#[test]
fn a_stem_hides_no_field_of_its_input() {
    let text = "{\"orders\": [{\"id\": 7}]}";
    let directory = Directory::new("stem", &[("orders.json", text)]);
    let (_, out, _) = directory.nq(&["orders.id", "orders.json"], "");
    assert_eq!(out, "[7]\n");
}

#[test]
fn options_follow_a_location_or_its_input() {
    let directory = Directory::new("options", &[("a.csv", "x;y\n1;2\n")]);
    for arguments in [
        &["it.y", "a.csv?delimiter=;"][..],
        &["it.y", "a.csv", "-O", "delimiter=;"],
        &["a.y", "a.csv?delimiter=;"],
        &["t.y", "t=a.csv?delimiter=;"],
    ] {
        let (code, out, err) = directory.nq(arguments, "");
        assert_eq!((code, out.as_str()), (0, "[2]\n"), "{arguments:?} {err}");
    }
    let (code, _, err) = directory.nq(&["it", "a.csv?delim=;"], "");
    assert_eq!(code, 1);
    assert!(err.contains("has no option 'delim'"), "{err}");
}

#[test]
fn a_configured_source_opens_only_where_a_query_names_it() {
    let configuration = "sources:\n  good: a.json\n  gone: nothere.json\n\
                         queries:\n  doubled: good.(it::int * 2)\n";
    let directory = Directory::new("lazy", &[("nq.yaml", configuration), ("a.json", "[1, 2]")]);
    let (code, out, err) = directory.nq(&["doubled"], "");
    assert_eq!((code, out.as_str()), (0, "[2, 4]\n"), "{err}");
    let (code, _, err) = directory.nq(&["gone"], "");
    assert_eq!(code, 1);
    assert!(
        err.contains("nq.yaml:3: sources.gone: nothere.json"),
        "{err}"
    );
}

#[test]
fn the_exit_code_says_whose_fault_it_is() {
    let directory = Directory::new("codes", &[]);
    for (query, code) in [("1 +", 2), ("nope", 2), ("1 // 0", 3)] {
        assert_eq!(directory.nq(&[query], "").0, code, "{query}");
    }
    assert_eq!(directory.nq(&["it", "nothere.json"], "").0, 1);
    assert_eq!(directory.nq(&["1", "--nope"], "").0, 2);
}

#[test]
fn a_closed_pipe_ends_quietly() {
    let directory = Directory::new("pipe", &[]);
    fs::write(directory.0.join("n.ndjson"), "{\"n\": 1}\n".repeat(100_000)).expect("a file");
    let mut child = Command::new(env!("CARGO_BIN_EXE_nq"))
        .args(["it", "n.ndjson", "-t", "ndjson"])
        .current_dir(&directory.0)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("nq runs");
    let mut stdout = child.stdout.take().expect("piped");
    stdout.read_exact(&mut [0; 9]).expect("a first row");
    drop(stdout);
    let output = child.wait_with_output().expect("nq ends");
    assert_eq!(output.status.code(), Some(0));
    assert!(output.stderr.is_empty());
}

#[test]
fn a_name_that_is_not_there_lists_those_that_are() {
    let directory = Directory::new("names", &[("a.json", "[{\"total\": 1}]")]);
    let (_, _, err) = directory.nq(&["totl", "a.json"], "");
    assert!(
        err.starts_with("error: name 'totl' not in scope\nnames here: "),
        "{err}"
    );
}

#[test]
fn any_text_in_backticks_is_a_name() {
    let rows = "{\"order id\": 1, \"2x\": \"a\", \"and\": true, \"a`b\": {\"+1\": 2}}\n";
    let config =
        "sources:\n  my orders: o.ndjson\nqueries:\n  big-ones: \"`my orders`.{`order id`}\"\n";
    let directory = Directory::new("backticks", &[("o.ndjson", rows), ("nq.yaml", config)]);
    let out = |query: &str| {
        let (code, out, err) = directory.nq(&[query, "o.ndjson", "-t", "ndjson"], "");
        assert_eq!(code, 0, "{query}: {err}");
        out
    };
    assert_eq!(
        out("it.{`order id`, `and`, n: `a``b`.`+1`, `2x`}"),
        "{\"order id\":1,\"and\":true,\"n\":2,\"2x\":\"a\"}\n"
    );
    assert_eq!(out("{`order id`: 1}"), "{\"order id\":1}\n");
    assert_eq!(out("it.(`an o` => `an o`.`order id`)"), "1\n");
    assert_eq!(out("`big-ones`"), "{\"order id\":1}\n");

    let err = |query: &str| {
        let (code, _, err) = directory.nq(&[query, "o.ndjson"], "");
        assert_ne!(code, 0, "{query}");
        err
    };
    assert!(err("it.``").contains("a name cannot be empty"));
    assert!(err("it.`a").contains("unexpected character '`'"));
    // A keyword in backticks is a name.
    assert!(err("`and`").contains("name 'and' not in scope"));
    let cast = err("it.`2x` + 1");
    assert!(cast.contains("cast it, e.g. it.`2x`::float"), "{cast}");

    let (_, schema, _) = directory.nq(&["schema", "o.ndjson"], "");
    for written in ["`order id`", "`2x`", "`and`", "`a``b`", "{`+1`}"] {
        assert!(schema.contains(written), "{written} in {schema}");
    }
    let (_, ty, err) = directory.nq(&["it.{`order id`}", "o.ndjson?infer=true", "--type"], "");
    assert_eq!(ty, "list({`order id`: int})\n", "{err}");
}

/// A view's file may be in a directory that is not there yet; one `-o` names
/// may not.
#[test]
fn a_view_makes_the_directory_of_its_file() {
    let configuration = "sources:\n  a: a.json\nviews:\n  v: {query: a, to: out/deep/v.json}\n";
    let directory = Directory::new("made", &[("nq.yaml", configuration), ("a.json", "[1]")]);
    let (code, _, error) = directory.nq(&["run", "--once"], "");
    assert_eq!(code, 0, "{error}");
    let made = error.matches("v: made the directory").count();
    assert_eq!(made, 1, "{error}");
    let (_, _, again) = directory.nq(&["run", "--once"], "");
    assert!(!again.contains("made the directory"), "{again}");
    let (code, _, error) = directory.nq(&["a", "-o", "nope/a.json"], "");
    assert!(code != 0 && error.contains("nope/a.json"), "{error}");
}
