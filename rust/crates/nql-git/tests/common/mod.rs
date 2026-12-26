//! Reading a source through the testing helpers, and `git`'s own answers.

#![allow(dead_code)]

use std::ffi::OsStr;
use std::path::Path;
use std::process::Command;

use nql::package::prelude::*;
use nql::package::testing::{follow, read};
use nql::types::ty::struct_element;
use nql_git::package;

/// Rows and their type.
#[derive(Clone)]
pub struct Rows {
    pub ty: NqlType,
    pub rows: Vec<Value>,
}

impl Rows {
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    /// The column of the stored field `name`.
    pub fn get(&self, name: &str) -> Vec<Value> {
        let index = struct_element(&self.ty)
            .field_index(name)
            .unwrap_or_else(|| panic!("no field {name}"));
        self.rows
            .iter()
            .map(|row| match row {
                Value::Struct(values) => values[index].clone(),
                other => panic!("{other:?}"),
            })
            .collect()
    }

    pub fn texts(&self, name: &str) -> Vec<String> {
        self.get(name).iter().map(string).collect()
    }

    /// The link's rows for each of these.
    pub fn follow(&self, name: &str) -> Vec<Rows> {
        let link = struct_element(&self.ty).link(name).expect("a link");
        follow(&self.ty, &self.rows, name)
            .unwrap()
            .into_iter()
            .map(|rows| Rows {
                ty: link.ty.clone(),
                rows,
            })
            .collect()
    }

    /// All of the link's rows, in one.
    pub fn flat(&self, name: &str) -> Rows {
        let link = struct_element(&self.ty).link(name).expect("a link");
        Rows {
            ty: link.ty.clone(),
            rows: self.follow(name).into_iter().flat_map(|r| r.rows).collect(),
        }
    }

    pub fn filter(&self, mut keep: impl FnMut(&Value) -> bool) -> Rows {
        Rows {
            ty: self.ty.clone(),
            rows: self.rows.iter().filter(|r| keep(r)).cloned().collect(),
        }
    }

    pub fn named(&self, field: &str, value: &str) -> Rows {
        let index = struct_element(&self.ty).field_index(field).unwrap();
        let found = self
            .filter(|row| matches!(row, Value::Struct(v) if v[index] == Value::Text(value.into())));
        assert_eq!(found.len(), 1, "one row with {field} = {value}");
        found
    }
}

pub fn string(value: &Value) -> String {
    match value {
        Value::Text(text) => text.to_string(),
        other => panic!("{other:?} is not text"),
    }
}

pub fn source(path: &Path, rev: Option<&str>) -> Source {
    let mut options = Options::at(path.to_str().unwrap());
    if let Some(rev) = rev {
        options = options.with("rev", rev);
    }
    package().open(options, &Context::none()).unwrap()
}

/// The `repository` struct.
pub fn repository(path: &Path, rev: Option<&str>) -> Rows {
    let source = source(path, rev);
    Rows {
        rows: read(&source).unwrap(),
        ty: source.ty,
    }
}

pub fn run_git<S: AsRef<OsStr>>(path: &Path, arguments: &[S], env: &[(&str, &OsStr)]) -> Vec<u8> {
    let mut command = Command::new("git");
    command
        .arg("-C")
        .arg(path)
        .args(["-c", "core.quotePath=false"])
        .args(arguments)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null");
    for (name, value) in env {
        command.env(name, value);
    }
    let output = command.output().expect("git runs");
    assert!(
        output.status.success(),
        "git: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

pub fn git(path: &Path, arguments: &[&str]) -> String {
    String::from_utf8_lossy(&run_git(path, arguments, &[])).into_owned()
}

fn nul_parts(output: &str) -> Vec<&str> {
    output.split_terminator('\0').collect()
}

/// Commits against `git log rev`: every stored field, in order.
pub fn check_log(path: &Path, rev: &str, commits: &Rows) {
    let format = "%H%x00%h%x00%s%x00%B%x00%an%x00%ae%x00%at%x00%cn%x00%ce%x00%ct%x00%P";
    let output = git(path, &["log", "-z", &format!("--format={format}"), rev]);
    let expected: Vec<Vec<&str>> = output
        .split_terminator('\0')
        .collect::<Vec<_>>()
        .chunks(11)
        .map(<[_]>::to_vec)
        .collect();
    assert_eq!(commits.len(), expected.len(), "commits of {rev}");
    for (row, expected) in commits.rows.iter().zip(&expected) {
        let Value::Struct(values) = row else { panic!() };
        let signature = |value: &Value| {
            let Value::Struct(parts) = value else {
                panic!()
            };
            let Value::Timestamp(time) = parts[2] else {
                panic!()
            };
            [string(&parts[0]), string(&parts[1]), time.secs.to_string()]
        };
        let sha = string(&values[0]);
        assert_eq!(sha, expected[0]);
        assert_eq!(string(&values[1]), expected[1], "short of {sha}");
        assert_eq!(string(&values[2]), expected[2], "summary of {sha}");
        assert_eq!(string(&values[3]), expected[3], "message of {sha}");
        assert_eq!(signature(&values[4]), expected[4..7], "author of {sha}");
        assert_eq!(signature(&values[5]), expected[7..10], "committer of {sha}");
        let parents = expected[10].split_whitespace().count() as i64;
        assert_eq!(values[6], Value::Int(parents), "parents of {sha}");
    }
    let parents = commits.follow("parents");
    for (found, expected) in parents.iter().zip(&expected) {
        let expected: Vec<&str> = expected[10].split_whitespace().collect();
        assert_eq!(found.texts("sha"), expected);
    }
}

const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

/// Each commit's changes against `git diff-tree` with its first parent.
pub fn check_changes(path: &Path, commits: &Rows) {
    let all = commits.follow("changes");
    for ((sha, found), parents) in commits
        .texts("sha")
        .iter()
        .zip(&all)
        .zip(commits.follow("parents"))
    {
        let old = parents.texts("sha").first().cloned();
        let old = old.as_deref().unwrap_or(EMPTY_TREE);
        let diff = |what: &str| git(path, &["diff-tree", "-r", "-M", "-z", what, old, sha]);
        let status = diff("--name-status");
        let numstat = diff("--numstat");
        let (mut status, mut numstat) = (
            nul_parts(&status).into_iter(),
            nul_parts(&numstat).into_iter(),
        );
        let mut expected = Vec::new();
        while let Some(letter) = status.next() {
            let status_name = match &letter[..1] {
                "A" => "added",
                "D" => "deleted",
                "M" => "modified",
                "R" => "renamed",
                "T" => "type",
                other => panic!("{other}"),
            };
            let counts: Vec<&str> = numstat.next().unwrap().split('\t').collect();
            let (old_path, new_path) = if status_name == "renamed" {
                (numstat.next(), numstat.next())
            } else {
                (None, Some(counts[2]))
            };
            let new_path = new_path.unwrap();
            assert_eq!(status.next(), old_path.or(Some(new_path)));
            if old_path.is_some() {
                assert_eq!(status.next(), Some(new_path));
            }
            let count = |text: &str| text.parse().map_or(Value::Null, Value::Int);
            expected.push(Value::Struct(vec![
                Value::Text(sha.as_str().into()),
                Value::Text(new_path.into()),
                old_path.map_or(Value::Null, |p| Value::Text(p.into())),
                Value::Text(status_name.into()),
                count(counts[0]),
                count(counts[1]),
            ]));
        }
        assert_eq!(found.rows, expected, "changes of {sha}");
    }
}

/// Each commit's files against `git ls-tree -r -l`.
pub fn check_files(path: &Path, commits: &Rows) {
    for (sha, found) in commits.texts("sha").iter().zip(commits.follow("files")) {
        let tree = git(path, &["ls-tree", "-r", "-l", "-z", "--full-tree", sha]);
        let expected: Vec<[String; 4]> = nul_parts(&tree)
            .iter()
            .map(|entry| {
                let (facts, path) = entry.split_once('\t').unwrap();
                let facts: Vec<&str> = facts.split_whitespace().collect();
                let size = if facts[3] == "-" { "0" } else { facts[3] };
                [path, facts[0], facts[2], size].map(str::to_string)
            })
            .collect();
        let sizes = found.get("size").into_iter().map(|v| match v {
            Value::Int(n) => n.to_string(),
            other => panic!("{other:?}"),
        });
        let found: Vec<[String; 4]> = found
            .texts("path")
            .into_iter()
            .zip(found.texts("mode"))
            .zip(found.texts("sha"))
            .zip(sizes)
            .map(|(((path, mode), sha), size)| [path, mode, sha, size])
            .collect();
        assert_eq!(found, expected, "files of {sha}");
    }
}

/// Each file's text, bytes and lines against `git cat-file`.
pub fn check_contents(path: &Path, files: &Rows) {
    let text = files.follow("text");
    let bytes = files.follow("bytes");
    let lines = files.follow("lines");
    for (i, (sha, kind)) in files
        .texts("sha")
        .iter()
        .zip(files.texts("kind"))
        .enumerate()
    {
        if kind == "submodule" {
            assert_eq!(
                (text[i].len(), bytes[i].len(), lines[i].len()),
                (0, 0, 0),
                "a submodule has no content"
            );
            continue;
        }
        let content = run_git(path, &["cat-file", "blob", sha], &[]);
        assert_eq!(bytes[i].rows, [Value::Bytes(content.as_slice().into())]);
        match std::str::from_utf8(&content) {
            Ok(content) => {
                assert_eq!(text[i].rows, [Value::Text(content.into())]);
                let expected: Vec<String> = content.lines().map(str::to_string).collect();
                assert_eq!(lines[i].texts("text"), expected);
                assert_eq!(
                    lines[i].get("number"),
                    (1..=expected.len() as i64)
                        .map(Value::Int)
                        .collect::<Vec<_>>()
                );
            }
            Err(_) => assert_eq!((text[i].len(), lines[i].len()), (0, 0)),
        }
    }
}
