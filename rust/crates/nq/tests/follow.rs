//! `nq --follow` and `nq run` as processes, over files that grow.

use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::thread;
use std::time::{Duration, Instant};

const NQ: &str = env!("CARGO_BIN_EXE_nq");
const LONG: Duration = Duration::from_secs(30);
const TOTALS: &str = "group(it.{team: team::text, n: n::int}, by: {team})\
                      .{team, total: sum(value.n)}";

/// An empty directory for one test.
fn directory(name: &str) -> PathBuf {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("follow")
        .join(name);
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).expect("a directory");
    path
}

fn append(path: &Path, line: &str) {
    let file = OpenOptions::new().create(true).append(true).open(path);
    writeln!(file.expect("the file"), "{line}").expect("a line appended");
}

fn row(team: &str, n: i64) -> String {
    format!(r#"{{"team":"{team}","n":{n}}}"#)
}

/// A running `nq`, stopped when dropped.
struct Nq {
    child: Child,
}

impl Nq {
    fn start(directory: &Path, args: &[&str], stdin: Stdio) -> Nq {
        let child = Command::new(NQ)
            .args(args)
            .current_dir(directory)
            .stdin(stdin)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("nq starts");
        Nq { child }
    }

    /// The lines of standard output as they come.
    fn lines(&mut self) -> Receiver<String> {
        let out = BufReader::new(self.child.stdout.take().expect("piped"));
        let (send, receive) = channel();
        thread::spawn(move || {
            for line in out.lines().map_while(Result::ok) {
                if send.send(line).is_err() {
                    return;
                }
            }
        });
        receive
    }

    fn interrupt(&self) {
        let pid = self.child.id().to_string();
        let status = Command::new("kill").args(["-INT", &pid]).status();
        assert!(status.expect("kill").success());
    }

    /// How it ended, and what it said on standard error.
    fn end(mut self) -> (ExitStatus, String) {
        let until = Instant::now() + LONG;
        while self.child.try_wait().expect("a child").is_none() {
            assert!(Instant::now() < until, "nq did not end");
            thread::sleep(Duration::from_millis(5));
        }
        let mut said = String::new();
        let error = self.child.stderr.take().expect("piped");
        BufReader::new(error)
            .read_to_string(&mut said)
            .expect("standard error");
        (self.child.wait().expect("a child"), said)
    }
}

impl Drop for Nq {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn next(lines: &Receiver<String>) -> String {
    lines.recv_timeout(LONG).expect("a line of output")
}

/// What a query gives over a file, as `nq` prints it on one line per row.
fn query(directory: &Path, query: &str, input: &str) -> String {
    let out = Command::new(NQ)
        .args([query, input, "-t", "ndjson"])
        .current_dir(directory)
        .output()
        .expect("nq runs");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Waits until `check` holds.
fn until(what: &str, mut check: impl FnMut() -> bool) {
    let until = Instant::now() + LONG;
    while !check() {
        assert!(Instant::now() < until, "waited for {what}");
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn changes_go_down_a_pipe() {
    let dir = directory("pipe");
    append(&dir.join("app.ndjson"), &row("a", 1));
    let args = ["--follow", TOTALS, "app.ndjson", "-t", "changes"];
    let mut first = Nq::start(&dir, &args, Stdio::null());
    let out = first.child.stdout.take().expect("piped");
    let args = ["--follow", "it", "changes:-", "-t", "changes"];
    let mut second = Nq::start(&dir, &args, Stdio::from(out));
    let lines = second.lines();

    assert!(next(&lines).contains(r#""type":"list(struct(team: text, total: int))""#));
    assert!(next(&lines).contains(r#"{"team":"a","total":1}"#));
    append(&dir.join("app.ndjson"), &row("b", 2));
    assert!(next(&lines).contains(r#"{"team":"b","total":2}"#));
    append(&dir.join("app.ndjson"), &row("a", 10));
    assert!(next(&lines).contains("11"));

    // The end of the first is the end of the second.
    first.interrupt();
    assert!(first.end().0.success());
    let (status, said) = second.end();
    assert!(status.success(), "{said}");
}

#[test]
fn a_change_is_out_soon_after_its_line() {
    let dir = directory("latency");
    let file = dir.join("app.ndjson");
    append(&file, &row("a", 1));
    let args = ["--follow", TOTALS, "app.ndjson", "-t", "changes"];
    let mut nq = Nq::start(&dir, &args, Stdio::null());
    let lines = nq.lines();
    next(&lines);
    next(&lines);

    let mut taken: Vec<Duration> = (0..40)
        .map(|i| {
            // At every point of the poll's interval.
            thread::sleep(Duration::from_millis(30 + i % 20));
            let start = Instant::now();
            append(&file, &row("a", 1));
            next(&lines);
            start.elapsed()
        })
        .collect();
    taken.sort();
    let (median, worst) = (taken[taken.len() / 2], taken[taken.len() - 1]);
    println!("latency: median {median:?}, worst {worst:?}");
    assert!(median < Duration::from_millis(200), "median {median:?}");
}

#[test]
fn a_changing_result_is_no_rows_in_a_pipe() {
    let dir = directory("refused");
    append(&dir.join("app.ndjson"), &row("a", 1));
    for format in [&[][..], &["-t", "ndjson"], &["-t", "table"]] {
        let mut args = vec!["--follow", TOTALS, "app.ndjson"];
        args.extend(format);
        let (status, said) = Nq::start(&dir, &args, Stdio::null()).end();
        assert_eq!(status.code(), Some(2), "{said}");
        assert!(said.contains("-t changes") && said.contains("-o"), "{said}");
    }
}

#[test]
fn a_file_is_kept_and_an_error_keeps_the_last_result() {
    let dir = directory("output");
    let file = dir.join("app.ndjson");
    append(&file, &row("a", 1));
    let args = ["--follow", TOTALS, "app.ndjson", "-o", "out.ndjson"];
    let nq = Nq::start(
        &dir,
        &[&args[..], &["--every", "20ms"]].concat(),
        Stdio::null(),
    );
    let read = || fs::read_to_string(dir.join("out.ndjson")).unwrap_or_default();
    until("the first rows", || read().contains(r#""total":1}"#));

    // A value that does not cast is an error of the result, until it is gone.
    append(&file, r#"{"team":"a","n":"x"}"#);
    append(&file, &row("b", 2));
    thread::sleep(Duration::from_millis(300));
    assert!(!read().contains("\"b\""), "{}", read());
    nq.interrupt();
    let (status, said) = nq.end();
    assert_eq!(status.code(), Some(3), "{said}");
    assert!(said.contains("error: cannot cast"), "{said}");
    assert!(said.contains("wrote 1 row to out.ndjson"), "{said}");
}

#[test]
fn views_are_run() {
    let dir = directory("views");
    let file = dir.join("app.ndjson");
    append(&file, &row("a", 1));
    let config = format!(
        "sources: {{app: app.ndjson}}\n\
         queries:\n  spend: |\n    {}\n\
         views:\n\
         \x20 spend: {{to: spend.json, every: 20ms}}\n\
         \x20 big: {{query: 'app[n::int > 1].{{n: n::int}}', to: report, every: 20ms}}\n\
         sinks:\n  report: big.json\n",
        TOTALS.replace("it.", "app.")
    );
    fs::write(dir.join("nq.yaml"), config).expect("nq.yaml");
    let read = |name: &str| {
        let text = fs::read_to_string(dir.join(name)).unwrap_or_default();
        text.replace([' ', '\n'], "")
    };

    // Until each has caught up, and then it ends.
    let (status, said) = Nq::start(&dir, &["run", "--once"], Stdio::null()).end();
    assert!(status.success(), "{said}");
    assert!(said.contains("spend: 1 row, up to date"), "{said}");
    assert!(said.contains("big: 0 rows, up to date"), "{said}");
    assert_eq!(read("spend.json"), r#"[{"team":"a","total":1}]"#);

    let nq = Nq::start(&dir, &["run"], Stdio::null());
    append(&file, &row("b", 2));
    until("both files", || {
        read("spend.json") == r#"[{"team":"a","total":1},{"team":"b","total":2}]"#
            && read("big.json") == r#"[{"n":2}]"#
    });
    nq.interrupt();
    let (status, said) = nq.end();
    assert!(status.success(), "{said}");
    assert!(said.contains("spend: wrote 2 rows to spend.json"), "{said}");
}

#[test]
fn a_failing_view_leaves_the_others() {
    let dir = directory("failing");
    append(&dir.join("app.ndjson"), &row("a", 1));
    let config = "sources: {app: app.ndjson}\n\
                  views:\n\
                  \x20 bad: {query: nosuch, to: bad.json}\n\
                  \x20 good: {query: app, to: good.json}\n";
    fs::write(dir.join("nq.yaml"), config).expect("nq.yaml");
    let (status, said) = Nq::start(&dir, &["run", "--once"], Stdio::null()).end();
    assert_eq!(status.code(), Some(2), "{said}");
    assert!(said.contains("bad: name 'nosuch' not in scope"), "{said}");
    assert!(dir.join("good.json").is_file(), "{said}");

    let config = "views: {v: {to: x.json, final: true}}\n";
    fs::write(dir.join("nq.yaml"), config).expect("nq.yaml");
    let (status, said) = Nq::start(&dir, &["run"], Stdio::null()).end();
    assert_eq!(status.code(), Some(1), "{said}");
    assert!(said.contains("final"), "{said}");
}

#[test]
fn a_log_is_followed_across_a_restart_of_its_writer() {
    let dir = directory("restart");
    let file = dir.join("app.ndjson");
    append(&file, &row("a", 1));
    let write = ["--follow", TOTALS, "app.ndjson", "-o", "totals.changes"];
    let writer = Nq::start(&dir, &write, Stdio::null());
    let log = || fs::read_to_string(dir.join("totals.changes")).unwrap_or_default();
    until("the log's value", || log().contains("\"set\""));

    let follow = ["--follow", "it", "totals.changes", "-o", "copy.json"];
    let follower = Nq::start(
        &dir,
        &[&follow[..], &["--every", "20ms"]].concat(),
        Stdio::null(),
    );
    let copy = || {
        let text = fs::read_to_string(dir.join("copy.json")).unwrap_or_default();
        text.replace([' ', '\n'], "")
    };
    until("the copy", || copy() == r#"[{"team":"a","total":1}]"#);

    // Killed, not stopped; what is appended meanwhile is in the next run.
    drop(writer);
    append(&file, &row("b", 2));
    let writer = Nq::start(&dir, &write, Stdio::null());
    until("the rows of both", || {
        copy() == r#"[{"team":"a","total":1},{"team":"b","total":2}]"#
    });
    append(&file, &row("a", 4));
    until("a later change", || copy().contains(r#""total":5"#));

    writer.interrupt();
    assert!(writer.end().0.success());
    follower.interrupt();
    let (status, said) = follower.end();
    assert!(status.success(), "{said}");
    let logged = query(&dir, "it", "totals.changes");
    assert_eq!(logged, query(&dir, TOTALS, "app.ndjson"));
}

/// The most memory the process has had, in KiB.
#[cfg(target_os = "linux")]
fn peak(nq: &Nq) -> u64 {
    let status = fs::read_to_string(format!("/proc/{}/status", nq.child.id())).expect("a status");
    let line = status.lines().find(|line| line.starts_with("VmHWM:"));
    let size = line.and_then(|line| line.split_whitespace().nth(1));
    size.expect("a peak").parse().expect("a number")
}

/// Takes `count` lines of output.
#[cfg(target_os = "linux")]
fn take(lines: &Receiver<String>, count: usize) {
    for _ in 0..count {
        next(lines);
    }
}

#[cfg(target_os = "linux")]
fn many(rows: usize) -> String {
    (0..rows)
        .map(|n| row("a", n as i64) + "\n")
        .collect()
}

/// A filter and projection of a log holds no more for more rows.
#[cfg(target_os = "linux")]
const KEPT_NOTHING: &str = "it[n::int >= 0].{team, n}";

/// The rows given before the memory is first looked at, and after.
#[cfg(target_os = "linux")]
const FIRST: usize = 50_000;
#[cfg(target_os = "linux")]
const MORE: usize = 200_000;

#[cfg(target_os = "linux")]
#[test]
fn rows_of_a_file_pass_in_constant_memory() {
    let dir = directory("memory_file");
    fs::write(dir.join("app.ndjson"), many(FIRST)).expect("a file");
    let args = ["--follow", KEPT_NOTHING, "app.ndjson", "-t", "ndjson"];
    let mut nq = Nq::start(&dir, &args, Stdio::null());
    let lines = nq.lines();
    take(&lines, FIRST);
    let first = peak(&nq);
    let file = OpenOptions::new().append(true).open(dir.join("app.ndjson"));
    let more = many(MORE);
    file.expect("the file")
        .write_all(more.as_bytes())
        .expect("rows appended");
    take(&lines, MORE);
    let after = peak(&nq);
    assert!(after < first + 30_000, "{first} KiB, then {after} KiB");
}

#[cfg(target_os = "linux")]
#[test]
fn rows_of_a_pipe_pass_in_constant_memory() {
    let dir = directory("memory_pipe");
    let args = ["--follow", KEPT_NOTHING, "-", "-t", "ndjson"];
    let mut nq = Nq::start(&dir, &args, Stdio::piped());
    let lines = nq.lines();
    let mut input = nq.child.stdin.take().expect("piped");
    input.write_all(many(FIRST).as_bytes()).expect("rows");
    take(&lines, FIRST);
    let first = peak(&nq);
    let more = many(MORE);
    let writer = thread::spawn(move || {
        input.write_all(more.as_bytes()).expect("rows");
        input
    });
    take(&lines, MORE);
    let after = peak(&nq);
    drop(writer.join().expect("written"));
    assert!(after < first + 30_000, "{first} KiB, then {after} KiB");
}
