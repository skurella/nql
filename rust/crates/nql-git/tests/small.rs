//! A repository made here with the awkward cases in it.

mod common;

use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use common::*;
use nql::package::prelude::*;
use nql::package::{Limit, BATCH_ROWS};
use nql::types::ty::struct_element;
use nql_git::package;

/// A directory removed when dropped.
struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        static MADE: AtomicUsize = AtomicUsize::new(0);
        let made = MADE.fetch_add(1, Ordering::Relaxed);
        let id = std::process::id();
        let path = std::env::temp_dir().join(format!("nql-git-{name}-{id}-{made}"));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Dir(path.canonicalize().unwrap())
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn init(dir: &Path) {
    git(dir, &["init", "-q", "-b", "main"]);
}

fn write(dir: &Path, path: impl AsRef<Path>, content: impl AsRef<[u8]>) {
    let path = dir.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

/// Commits what is in the index, `minute` minutes in.
fn commit(dir: &Path, minute: u32, author: &OsStr, message: &OsStr) {
    let date = OsString::from(format!("{} +0200", 1_700_000_000 + 60 * minute));
    let arguments = [
        OsStr::new("commit"),
        OsStr::new("-q"),
        OsStr::new("--allow-empty"),
        OsStr::new("-m"),
        message,
    ];
    let env = [
        ("GIT_AUTHOR_NAME", author),
        ("GIT_AUTHOR_EMAIL", OsStr::new("a@example.com")),
        ("GIT_AUTHOR_DATE", date.as_os_str()),
        ("GIT_COMMITTER_NAME", OsStr::new("Committer")),
        ("GIT_COMMITTER_EMAIL", OsStr::new("c@example.com")),
        ("GIT_COMMITTER_DATE", date.as_os_str()),
    ];
    run_git(dir, &arguments, &env);
}

/// A commit whose author and message are not UTF-8, written as an object:
/// `git commit` would convert them.
fn latin1_commit(dir: &Path, minute: u32) {
    let tree = git(dir, &["rev-parse", "HEAD^{tree}"]);
    let parent = git(dir, &["rev-parse", "HEAD"]);
    let time = 1_700_000_000 + 60 * minute;
    let mut object = format!("tree {}\nparent {}\n", tree.trim(), parent.trim()).into_bytes();
    object.extend(b"author Jos\xe9 <a@example.com> ");
    object.extend(format!("{time} +0200\ncommitter C <c@example.com> {time} +0200\n\n").bytes());
    object.extend(b"caf\xe9\n");
    fs::write(dir.join(".git/latin1"), object).unwrap();
    let sha = git(dir, &["hash-object", "-t", "commit", "-w", ".git/latin1"]);
    git(dir, &["update-ref", "HEAD", sha.trim()]);
}

fn commit_all(dir: &Path, minute: u32, message: &str) {
    git(dir, &["add", "-A"]);
    commit(dir, minute, OsStr::new("Ann"), OsStr::new(message));
}

fn history() -> Dir {
    let dir = Dir::new("history");
    let d = dir.0.as_path();
    init(d);
    let numbered: String = (1..=30).map(|i| format!("line {i}\n")).collect();
    write(d, "a.txt", "one\ntwo\r\nthree");
    write(d, "dir/deep/b.txt", &numbered);
    write(d, "data.bin", [0u8, 1, 2, 255, 10, 0]);
    write(d, "empty", "");
    write(d, ".hidden", "x\n");
    write(d, "gone.rs", "fn gone() {}\n");
    write(d, "run.sh", "#!/bin/sh\n");
    write(d, "latin1.txt", b"caf\xe9\n");
    write(
        d,
        OsStr::from_bytes(b"na\xefve/n\xe9.md"),
        "non-UTF-8 name\n",
    );
    symlink("a.txt", d.join("link")).unwrap();
    commit_all(d, 1, "first");
    git(d, &["tag", "v1"]);

    git(d, &["checkout", "-q", "-b", "side"]);
    write(d, "a.txt", "one\ntwo\nthree\nfour\n");
    commit_all(d, 2, "side: more");

    git(d, &["checkout", "-q", "main"]);
    git(d, &["mv", "dir/deep/b.txt", "dir/c.txt"]);
    write(d, "dir/c.txt", numbered.replace("line 7\n", "seven\n"));
    commit_all(d, 3, "rename");
    git(
        d,
        &["-c", "user.name=M", "-c", "user.email=m@example.com"]
            .iter()
            .chain(&["merge", "-q", "--no-ff", "--no-commit", "side"])
            .copied()
            .collect::<Vec<_>>(),
    );
    commit(d, 4, OsStr::new("Ann"), OsStr::new("merge side"));
    commit(
        d,
        5,
        OsStr::new("Ann"),
        OsStr::new("empty commit\nstill the summary\n\nA body,\n\nof two paragraphs."),
    );

    write(d, "data.bin", [0u8, 9]);
    fs::set_permissions(d.join("run.sh"), fs::Permissions::from_mode(0o755)).unwrap();
    fs::remove_file(d.join("link")).unwrap();
    write(d, "link", "no longer a link\n");
    fs::remove_file(d.join("gone.rs")).unwrap();
    git(d, &["add", "-A"]);
    let head = git(d, &["rev-parse", "HEAD"]);
    let module = format!("160000,{},module", head.trim());
    // A commit of another repository: not an object of this one.
    let module = module.replace(head.trim(), &"1234567890".repeat(4));
    git(d, &["update-index", "--add", "--cacheinfo", &module]);
    commit(d, 6, OsStr::new("Ann"), OsStr::new("kinds"));
    latin1_commit(d, 7);
    git(
        d,
        &[
            "-c",
            "user.name=T",
            "-c",
            "user.email=t@example.com",
            "tag",
            "-a",
            "v2",
            "-m",
            "release\n\ntwo",
        ],
    );
    git(d, &["tag", "tree", "HEAD^{tree}"]);
    dir
}

#[test]
fn everything_is_gits() {
    let dir = history();
    let d = dir.0.as_path();
    let repository = repository(d, None);
    let commits = repository.flat("commits");
    assert_eq!(commits.len(), 7);
    check_log(d, "HEAD", &commits);
    check_changes(d, &commits);
    // `git ls-tree` gives raw names; ours are lossy, as its output read here is.
    check_files(d, &commits);
    check_contents(d, &commits.flat("files"));
}

#[test]
fn the_awkward_cases_are_there() {
    let dir = history();
    let repository = repository(&dir.0, None);
    assert_eq!(repository.texts("path"), [dir.0.to_str().unwrap()]);
    assert_eq!(repository.texts("branch"), ["main"]);
    let commits = repository.flat("commits");
    assert_eq!(commits.texts("summary")[0], "caf\u{fffd}");
    let authors = commits.get("author");
    assert!(format!("{:?}", authors[0]).contains("Jos\u{fffd}"));
    let changes = commits.flat("changes");
    let mut statuses = changes.texts("status");
    statuses.sort();
    statuses.dedup();
    assert_eq!(
        statuses,
        ["added", "deleted", "modified", "renamed", "type"]
    );
    let renamed = changes.filter(|c| format!("{c:?}").contains("renamed"));
    assert_eq!(renamed.texts("old_path"), ["dir/deep/b.txt"]);
    assert_eq!(renamed.flat("file").texts("path"), ["dir/c.txt"]);

    // The file of every change that left one, a non-UTF-8 name included.
    for (change, file) in changes.texts("status").iter().zip(changes.follow("file")) {
        assert_eq!(file.len(), usize::from(change != "deleted"), "{change}");
    }
    let files = repository.flat("files");
    let odd = files.named("path", "na\u{fffd}ve/n\u{fffd}.md");
    assert_eq!(
        odd.flat("text").rows,
        [Value::Text("non-UTF-8 name\n".into())]
    );
    assert_eq!(files.named("path", "latin1.txt").flat("text").len(), 0);
    let hidden = files.named("path", ".hidden");
    assert_eq!(hidden.get("extension"), [Value::Null]);
    let kinds = ["module", "run.sh", "a.txt"].map(|p| files.named("path", p).texts("kind"));
    assert_eq!(kinds.concat(), ["submodule", "executable", "file"]);

    let branches = repository.flat("branches");
    assert_eq!(branches.texts("name"), ["main", "side"]);
    assert_eq!(
        branches.flat("commit").texts("summary"),
        ["caf\u{fffd}", "side: more"]
    );
    let tags = repository.flat("tags");
    assert_eq!(tags.texts("name"), ["tree", "v1", "v2"]);
    assert_eq!(
        tags.get("message"),
        [
            Value::Null,
            Value::Null,
            Value::Text("release\n\ntwo\n".into())
        ]
    );
    let tagged = tags.follow("commit");
    assert_eq!(tagged.iter().map(Rows::len).collect::<Vec<_>>(), [0, 1, 1]);
    assert_eq!(tagged[1].texts("summary"), ["first"]);
}

#[test]
fn rev_and_a_directory_inside() {
    let dir = history();
    let inside = repository(&dir.0.join("dir"), Some("side"));
    assert_eq!(inside.texts("path"), [dir.0.to_str().unwrap()]);
    assert_eq!(
        inside.flat("commits").texts("summary"),
        ["side: more", "first"]
    );
    assert_eq!(inside.flat("files").named("path", "a.txt").len(), 1);
    // `head` and `branch` are HEAD's, whatever `rev` is.
    assert_eq!(inside.texts("branch"), ["main"]);
    assert_eq!(inside.flat("head").texts("summary"), ["caf\u{fffd}"]);

    let by_path = Options::new().with("path", dir.0.to_str().unwrap());
    assert!(package().open(by_path, &Context::none()).is_ok());
    let scheme = Options::at(&format!("git:{}", dir.0.display()));
    assert!(package().open(scheme, &Context::none()).is_ok());
    let error = |options: Options| package().open(options, &Context::none()).unwrap_err().0;
    assert!(error(Options::at("/")).starts_with("opening the git repository at /: git: "));
    assert!(error(Options::at(dir.0.to_str().unwrap()).with("rev", "nope")).contains("rev 'nope'"));
    assert!(error(Options::new()).contains("no 'location'"));
    assert!(error(Options::at(".").with("branch", "x")).contains("unknown field"));
}

#[test]
fn a_limit_and_only_some_fields() {
    let dir = history();
    let source = source(&dir.0, None);
    let commits = struct_element(&source.ty).link("commits").unwrap();
    let request = Request {
        limit: Some(Limit {
            skip: 1,
            take: Some(2),
        }),
        fields: Some(vec!["summary".into()]),
        ..Request::default()
    };
    assert_eq!(commits.reader.accept(&request), Accept::Exactly);
    let filtered = Request {
        by: vec!["sha".into()],
        ..request.clone()
    };
    assert_eq!(commits.reader.accept(&filtered), Accept::No);
    assert!(commits
        .reader
        .describe(&request)
        .ends_with(", skipping 1, at most 2"));
    let rows = commits
        .reader
        .read(&[Vec::new()], &request, &Run::new())
        .unwrap()
        .collect_rows()
        .unwrap();
    let summaries: Vec<Value> = rows
        .iter()
        .map(|row| {
            let Value::Struct(values) = row else { panic!() };
            assert_eq!(values[0], Value::Null);
            values[2].clone()
        })
        .collect();
    assert_eq!(
        summaries,
        ["kinds", "empty commit still the summary"].map(|s| Value::Text(s.into()))
    );

    let run = Run::new();
    run.cancel();
    let mut batches = commits
        .reader
        .read(&[Vec::new()], &Request::default(), &run)
        .unwrap();
    assert!(batches.next().unwrap().is_err());
}

#[test]
fn many_rows_come_in_batches_with_their_keys() {
    let dir = Dir::new("batches");
    init(&dir.0);
    write(&dir.0, "big.txt", "x\n".repeat(BATCH_ROWS + 1));
    write(&dir.0, "small.txt", "y\n");
    write(&dir.0, "none.txt", "");
    commit_all(&dir.0, 1, "big");
    let files = repository(&dir.0, None).flat("files");
    let lines = files.follow("lines");
    assert_eq!(
        lines.iter().map(Rows::len).collect::<Vec<_>>(),
        [BATCH_ROWS + 1, 0, 1]
    );
    let link = struct_element(&files.ty).link("lines").unwrap();
    let keys: Vec<Vec<Value>> = files
        .get("sha")
        .into_iter()
        .zip(files.get("kind"))
        .map(|(sha, kind)| vec![sha, kind])
        .collect();
    let batches = link
        .reader
        .read(&keys, &Request::default(), &Run::new())
        .unwrap();
    assert_eq!(
        batches.map(|b| b.unwrap().len()).collect::<Vec<_>>().len(),
        2
    );
}

#[test]
fn a_repository_with_no_commits() {
    let dir = Dir::new("empty");
    init(&dir.0);
    let repository = repository(&dir.0, None);
    assert_eq!(repository.texts("branch"), ["main"]);
    for link in ["head", "commits", "branches", "tags", "files"] {
        assert_eq!(repository.flat(link).len(), 0, "{link}");
    }
}

#[test]
fn a_shallow_clone_ends_the_history() {
    let dir = history();
    let clone = Dir::new("shallow");
    let from = format!("file://{}", dir.0.display());
    git(&clone.0, &["clone", "-q", "--depth", "2", &from, "."]);
    let commits = repository(&clone.0, None).flat("commits");
    assert_eq!(commits.len(), 2);
    check_log(&clone.0, "HEAD", &commits);
    check_changes(&clone.0, &commits);
}

/// The `source`'s history, cloned without its blobs.
fn blobless(source: &Path) -> Dir {
    let clone = Dir::new("blobless");
    git(source, &["config", "uploadpack.allowFilter", "true"]);
    let url = format!("file://{}", source.display());
    let to = clone.0.to_str().unwrap();
    git(
        source,
        &[
            "clone",
            "-q",
            "--filter=blob:none",
            "--no-checkout",
            &url,
            to,
        ],
    );
    clone
}

/// The field `name` of every row is an error value that says an object is
/// missing.
fn missing(rows: &Rows, name: &str) {
    for value in rows.get(name) {
        let Value::Error(message) = &value else {
            panic!("{name}: {value:?}")
        };
        assert!(message.contains("is missing from this clone"), "{message}");
    }
}

#[test]
fn a_blob_that_is_not_there_is_an_error_value() {
    let dir = Dir::new("whole");
    let d = dir.0.as_path();
    init(d);
    let lines: String = (0..20).map(|i| format!("line {i}\n")).collect();
    write(d, "a", &lines);
    write(d, "kept", "one\n");
    git(d, &["add", "."]);
    commit(d, 1, OsStr::new("A"), OsStr::new("added"));
    git(d, &["mv", "kept", "moved"]);
    commit(d, 2, OsStr::new("A"), OsStr::new("moved as it was"));
    git(d, &["mv", "a", "b"]);
    write(d, "b", format!("{lines}more\n"));
    git(d, &["add", "."]);
    commit(d, 3, OsStr::new("A"), OsStr::new("moved and changed"));
    write(d, "moved", "two\n");
    git(d, &["add", "."]);
    commit(d, 4, OsStr::new("A"), OsStr::new("changed"));

    let clone = blobless(d);
    let repository = repository(&clone.0, None);
    let files = repository.flat("files");
    assert_eq!(files.texts("path"), ["b", "moved"]);
    missing(&files, "size");
    // A link of one row gives that row; so does a list of lines, whose count is
    // then no number.
    for link in ["text", "bytes", "lines"] {
        for found in files.follow(link) {
            assert_eq!(found.len(), 1, "{link}");
            let Value::Error(message) = &found.rows[0] else {
                panic!("{link}: {:?}", found.rows)
            };
            assert!(message.contains("is missing from this clone"), "{message}");
        }
    }
    let changes = repository.flat("commits").follow("changes");
    let [changed, renamed, moved, added] = &changes[..] else {
        panic!("{} commits", changes.len())
    };
    assert_eq!(changed.texts("path"), ["moved"]);
    missing(changed, "added");
    missing(changed, "deleted");
    // Whether `a` became `b` cannot be told: one row that says why.
    let [row] = &renamed.rows[..] else {
        panic!("{:?}", renamed.rows)
    };
    let Value::Error(message) = row else {
        panic!("{row:?}")
    };
    assert!(message.contains("is missing from this clone"), "{message}");
    // The same object needs no content to be known as renamed.
    assert_eq!(moved.texts("status"), ["renamed"]);
    assert_eq!(moved.get("added"), [Value::Int(0)]);
    assert_eq!(added.texts("path"), ["a", "kept"]);
    missing(added, "added");
}
