//! The seven streaming problems of `examples/streaming`, each run once over
//! its files, followed while they grow, and killed and started again. All must
//! give what `expected` works out from the rows.

mod expected;

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;

const NQ: &str = env!("CARGO_BIN_EXE_nq");
const LONG: Duration = Duration::from_secs(60);

/// One problem: its directory, the files that grow, and each view's query and
/// output file.
struct Problem {
    name: &'static str,
    files: &'static [&'static str],
    views: &'static [(&'static str, &'static str)],
}

const WINDOWS: Problem = Problem {
    name: "clicks-per-window",
    files: &["clicks.ndjson"],
    views: &[("per_window", "out.ndjson")],
};
const TOP: Problem = Problem {
    name: "top-pages",
    files: &["clicks.ndjson"],
    views: &[("trending", "out.ndjson")],
};
const SESSIONS: Problem = Problem {
    name: "sessions",
    files: &["clicks.ndjson"],
    views: &[("sessions", "out.ndjson")],
};
const SLA: Problem = Problem {
    name: "shipping-sla",
    files: &["orders.ndjson", "shipments.ndjson"],
    views: &[
        ("late_orders", "late_orders.ndjson"),
        ("daily", "daily.ndjson"),
    ],
};
const PAYMENTS: Problem = Problem {
    name: "payments-eur",
    files: &["payments.ndjson", "rates.ndjson"],
    views: &[("payments_eur", "out.ndjson")],
};
const TAKEOVER: Problem = Problem {
    name: "account-takeover",
    files: &["logins.ndjson"],
    views: &[("takeovers", "out.ndjson")],
};
const DOCUMENTS: Problem = Problem {
    name: "customer-360",
    files: &["customers.changes", "orders.changes", "order_items.changes"],
    views: &[("customer_docs", "out.ndjson")],
};

fn example(problem: &Problem) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/streaming")
        .join(problem.name)
}

/// A copy of the problem's configuration in an empty directory.
fn directory(problem: &Problem, mode: &str) -> PathBuf {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("problems")
        .join(format!("{}-{mode}", problem.name));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).expect("a directory");
    let config = example(problem).join("nq.yaml");
    fs::copy(config, path.join("nq.yaml")).expect("the configuration");
    path
}

/// The rows of lines of JSON, as a multiset: in the order of their text.
fn rows(text: &str) -> Vec<Value> {
    let mut rows: Vec<Value> = text
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    rows.sort_by_key(Value::to_string);
    rows
}

/// Equal, but for how a number is written and a last bit of a product.
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(a), Value::Number(b)) => {
            (a.as_f64().unwrap() - b.as_f64().unwrap()).abs() < 1e-9
        }
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same(a, b))
        }
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len() && a.iter().all(|(k, v)| b.get(k).is_some_and(|w| same(v, w)))
        }
        _ => a == b,
    }
}

#[track_caller]
fn agree(view: &str, given: &[Value], expected: &[Value]) {
    let equal =
        given.len() == expected.len() && given.iter().zip(expected).all(|(a, b)| same(a, b));
    let show = |rows: &[Value]| rows.iter().map(|r| format!("{r}\n")).collect::<String>();
    assert!(
        equal,
        "{view} gave\n{}and not\n{}",
        show(given),
        show(expected)
    );
}

fn expected_rows(view: &str, problem: &Problem) -> Vec<Value> {
    let mut rows = expected::of(view, &example(problem));
    rows.sort_by_key(Value::to_string);
    rows
}

/// Each view's query run once over the whole files.
fn once(problem: &Problem) {
    for (view, _) in problem.views {
        let out = Command::new(NQ)
            .args([view, "-t", "ndjson"])
            .current_dir(example(problem))
            .output()
            .expect("nq runs");
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{said}");
        let given = rows(&String::from_utf8_lossy(&out.stdout));
        agree(view, &given, &expected_rows(view, problem));
    }
}

/// What following each view does can be said, with and without final rows.
fn explained(problem: &Problem) {
    for (view, _) in problem.views {
        for more in [&[][..], &["--final"]] {
            let out = Command::new(NQ)
                .args(["explain", view, "--follow"])
                .args(more)
                .current_dir(example(problem))
                .output()
                .expect("nq runs");
            let said = String::from_utf8_lossy(&out.stderr);
            assert!(out.status.success(), "{view}: {said}");
        }
    }
}

/// `nq run` over the directory, stopped when dropped.
struct Running(Child);

impl Running {
    fn start(directory: &Path) -> Running {
        let child = Command::new(NQ)
            .arg("run")
            .current_dir(directory)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("nq starts");
        Running(child)
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The files of a problem given out in pieces of any length, which may end
/// within a line, in an order a seed decides.
struct Feeder {
    directory: PathBuf,
    /// Each file and what of it is still to come.
    left: Vec<(&'static str, Vec<u8>)>,
    seed: u64,
}

impl Feeder {
    fn new(problem: &Problem, directory: &Path, seed: u64) -> Feeder {
        let left = problem.files.iter().map(|&file| {
            let bytes = fs::read(example(problem).join(file)).expect("the data");
            // A log of changes starts with its header and its first value.
            let ready = match file.ends_with(".changes") {
                true => bytes
                    .split_inclusive(|b| *b == b'\n')
                    .take(2)
                    .map(<[u8]>::len)
                    .sum(),
                false => 0,
            };
            fs::write(directory.join(file), &bytes[..ready]).expect("the file");
            (file, bytes[ready..].to_vec())
        });
        Feeder {
            left: left.collect(),
            directory: directory.to_path_buf(),
            seed,
        }
    }

    fn random(&mut self, below: usize) -> usize {
        self.seed = self.seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        (self.seed >> 33) as usize % below
    }

    /// Appends one piece; false where none is left.
    fn feed(&mut self) -> bool {
        self.left.retain(|(_, bytes)| !bytes.is_empty());
        if self.left.is_empty() {
            return false;
        }
        let file = self.random(self.left.len());
        let length = 1 + self.random(300);
        let (name, bytes) = &mut self.left[file];
        let piece: Vec<u8> = bytes.drain(..length.min(bytes.len())).collect();
        let file = OpenOptions::new()
            .append(true)
            .open(self.directory.join(&**name));
        file.expect("the file")
            .write_all(&piece)
            .expect("a piece appended");
        true
    }
}

/// Waits until every view's file holds what is expected, and looks again a
/// little later: what was right stays so.
fn settle(problem: &Problem, directory: &Path) {
    let read = |file: &str| rows(&fs::read_to_string(directory.join(file)).unwrap_or_default());
    let until = Instant::now() + LONG;
    for pause in [false, true] {
        if pause {
            thread::sleep(Duration::from_millis(500));
        }
        for (view, file) in problem.views {
            let expected = expected_rows(view, problem);
            loop {
                let given = read(file);
                let equal = given.len() == expected.len()
                    && given.iter().zip(&expected).all(|(a, b)| same(a, b));
                if equal || pause || Instant::now() > until {
                    agree(view, &given, &expected);
                    break;
                }
                thread::sleep(Duration::from_millis(20));
            }
        }
    }
}

fn followed(problem: &Problem) {
    let directory = directory(problem, "followed");
    let mut feeder = Feeder::new(problem, &directory, 7);
    let _running = Running::start(&directory);
    while feeder.feed() {
        thread::sleep(Duration::from_millis(5));
    }
    settle(problem, &directory);
}

/// Killed twice on the way, without warning.
fn restarted(problem: &Problem) {
    let directory = directory(problem, "restarted");
    let mut feeder = Feeder::new(problem, &directory, 11);
    for pieces in [6, 9] {
        let running = Running::start(&directory);
        for _ in 0..pieces {
            feeder.feed();
            thread::sleep(Duration::from_millis(30));
        }
        drop(running);
    }
    while feeder.feed() {}
    let _running = Running::start(&directory);
    settle(problem, &directory);
}

/// With `final: true`, each row once, when it can no longer change: no row
/// but of the whole result.
fn only_final(problem: &Problem) {
    let directory = directory(problem, "final");
    let config = fs::read_to_string(directory.join("nq.yaml")).expect("the configuration");
    let config = config.replace(".ndjson}", ".ndjson, final: true}");
    fs::write(directory.join("nq.yaml"), config).expect("the configuration");
    for file in problem.files {
        fs::copy(example(problem).join(file), directory.join(file)).expect("the data");
    }
    let out = Command::new(NQ)
        .args(["run", "--once"])
        .current_dir(&directory)
        .output()
        .expect("nq runs");
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{said}");
    for (view, file) in problem.views {
        let given = rows(&fs::read_to_string(directory.join(file)).expect("the view"));
        let expected = expected_rows(view, problem);
        assert!(!given.is_empty(), "{view}: nothing is final");
        for row in &given {
            assert!(expected.iter().any(|e| same(row, e)), "{view}: {row}");
        }
    }
}

macro_rules! problem {
    ($name:ident, $problem:expr) => {
        mod $name {
            use super::*;

            #[test]
            fn once_over_the_files() {
                once(&$problem);
            }

            #[test]
            fn what_following_does() {
                explained(&$problem);
            }

            #[test]
            fn followed_as_they_grow() {
                followed(&$problem);
            }

            #[test]
            fn killed_and_started_again() {
                restarted(&$problem);
            }
        }
    };
}

problem!(windows, WINDOWS);
problem!(top_pages, TOP);
problem!(sessions, SESSIONS);
problem!(shipping_sla, SLA);
problem!(payments, PAYMENTS);
problem!(takeover, TAKEOVER);
problem!(documents, DOCUMENTS);

#[test]
fn final_rows_once() {
    for problem in [WINDOWS, TOP, SLA, PAYMENTS, TAKEOVER] {
        only_final(&problem);
    }
}

#[test]
fn final_sessions_once() {
    only_final(&SESSIONS);
}
