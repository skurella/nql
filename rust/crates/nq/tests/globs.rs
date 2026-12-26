//! `nq` over a glob or a directory of files.

use std::path::PathBuf;
use std::process::Command;

fn dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("nq-globs-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("logs")).unwrap();
    for (file, content) in [
        ("logs/app-2.ndjson", "{\"n\":2}\n"),
        ("logs/app-1.ndjson", "{\"n\":1}\n"),
        ("sales-1.csv", "n\n1\n"),
        ("sales-2.csv", "n\n2\n3\n"),
        ("odd[1].csv", "n\n9\n"),
    ] {
        std::fs::write(dir.join(file), content).unwrap();
    }
    let status = Command::new("gzip")
        .args(["-k", "sales-1.csv"])
        .current_dir(&dir)
        .status();
    assert!(status.unwrap().success());
    dir
}

/// What `nq` prints, or says on standard error, in `dir`, which is also home.
fn nq(dir: &PathBuf, arguments: &[&str]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_nq"))
        .args(arguments)
        .current_dir(dir)
        .env("HOME", dir)
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    let out = if output.status.success() {
        output.stdout
    } else {
        output.stderr
    };
    String::from_utf8(out).unwrap().trim_end().to_string()
}

#[test]
fn a_glob_is_one_input_of_its_files() {
    let dir = dir("run");
    for (arguments, expected) in [
        (&["count(it)", "logs/*.ndjson"][..], "2"),
        (&["it.(n::int)", "logs/app-?.ndjson"], "[1, 2]"),
        (&["sum(it.n)", "sales-*.csv"], "6"),
        (&["sum(it.n)", "sales-1.csv.gz"], "1"),
        (&["sum(it.n)", "~/sales-*.csv"], "6"),
        (&["sum(it.n)", "csv:sales-*.csv"], "6"),
        (&["sum(it.n)", "odd[1].csv"], "9"),
        (&["sum(it.n)", "sales-?.csv?types=infer"], "6"),
        // The name of a glob is its directory's.
        (&["count(logs)", "logs/*.ndjson"], "2"),
        // A location alone is shown.
        (&["logs/*.ndjson", "-t", "ndjson"], "{\"n\":1}\n{\"n\":2}"),
    ] {
        assert_eq!(nq(&dir, arguments), expected, "{arguments:?}");
    }
    for (location, expected) in [
        ("logs/*.json", "logs/*.json: no file matches"),
        ("logs/*.xyz", "no file matches 'logs/*.xyz'"),
    ] {
        let said = nq(&dir, &["count(it)", location]);
        assert!(said.contains(expected), "{said}");
    }
}
