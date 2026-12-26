//! `nql outcomes QUERIES.json OUT.json`: what each generated query does, in
//! the form `python/tools/querydiff.py`'s `outcome` records.
//!
//! The input is `querydiff.py generate`'s JSON list of `[catalog, query]`;
//! the output is a list of `[catalog, query, outcome]` rows, where the
//! outcome is `["parse", text]`, `["error", text]`,
//! `["ok", type, plan, hovers, graph, value]`, `["crash", message]` or
//! `["timeout"]`.
//!
//! Queries run in chunks in worker child processes (this executable,
//! re-spawned with a hidden subcommand), so a stack overflow or an abort
//! loses no more than the query that caused it. A worker prints one outcome
//! line per query; the parent kills a worker that is silent for
//! `WATCHDOG` (the query it was running is a `["timeout"]`), and records a
//! worker that dies on its own as a `["crash", ...]` of the query it was
//! running. Each chunk's rows are written to `OUT.json.parts/` as soon as
//! the chunk is done, together with the chunk's queries and the worker
//! executable's identity, and a rerun skips the chunks already written for
//! the same queries and executable. The parts directory goes once `OUT.json`
//! is written.

use std::fmt::Write as _;
use std::io::{BufRead, BufReader, Read, Write};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use nql::exec::Executor;
use nql::plan::builder::Builder;
use nql::plan::format::{format_lqp, TypeFormatter};
use nql::syntax::error_format::format_error;
use nql::syntax::parser::parse;
use nql::syntax::pychar::py_repr_str;
use nql::tooling::{plan_graph, typed_spans};
use nql::types::element::Kind;
use nql::types::ty::NqlType;
use nql::types::value::{format_float, TypeKind, TypeValue, Value};
use serde_json::Value as Json;

use crate::describe::{catalogs, functions, types};

/// Queries per worker process.
const CHUNK: usize = 200;
/// How long a worker may take on one query.
const WATCHDOG: Duration = Duration::from_secs(10);

const USAGE: &str = "usage: nql outcomes QUERIES.json OUT.json";

pub fn run(args: &[String]) -> ExitCode {
    let [queries, out] = args else {
        eprintln!("{USAGE}");
        return ExitCode::FAILURE;
    };
    let text = std::fs::read_to_string(queries).unwrap_or_else(|e| panic!("{queries}: {e}"));
    let pairs: Vec<(String, String)> =
        serde_json::from_str(&text).unwrap_or_else(|e| panic!("{queries}: {e}"));
    let parts = PathBuf::from(format!("{out}.parts"));
    std::fs::create_dir_all(&parts).expect("create the parts directory");
    let exe = std::env::current_exe().expect("the current executable");
    let identity = exe_identity(&exe);

    let mut rows: Vec<Json> = Vec::with_capacity(pairs.len());
    for (index, chunk) in pairs.chunks(CHUNK).enumerate() {
        let part = parts.join(format!("chunk-{index:06}.json"));
        let done = read_part(&part, chunk, &identity);
        let outcomes = match done {
            Some(outcomes) => outcomes,
            None => {
                let outcomes = run_chunk(&exe, chunk, WATCHDOG);
                let json = serde_json::json!({
                    "exe": identity,
                    "pairs": chunk,
                    "rows": outcomes,
                });
                let tmp = part.with_extension("tmp");
                std::fs::write(&tmp, serde_json::to_string(&json).expect("serialise"))
                    .expect("write a part");
                std::fs::rename(&tmp, &part).expect("rename a part");
                eprintln!("chunk {}/{} done", index + 1, pairs.len().div_ceil(CHUNK));
                outcomes
            }
        };
        for ((catalog, query), outcome) in chunk.iter().zip(outcomes) {
            rows.push(Json::Array(vec![
                Json::from(catalog.clone()),
                Json::from(query.clone()),
                outcome,
            ]));
        }
    }
    std::fs::write(out, serde_json::to_string(&rows).expect("serialise"))
        .expect("write the output");
    let _ = std::fs::remove_dir_all(&parts);
    ExitCode::SUCCESS
}

/// Which executable a part's outcomes came from: path, mtime and size.
fn exe_identity(exe: &Path) -> String {
    let meta = std::fs::metadata(exe).expect("stat the executable");
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    format!("{}:{mtime}:{}", exe.display(), meta.len())
}

/// The outcomes of a chunk written earlier, if the file holds this chunk's
/// queries, run by the same worker executable.
fn read_part(path: &Path, chunk: &[(String, String)], identity: &str) -> Option<Vec<Json>> {
    let text = std::fs::read_to_string(path).ok()?;
    let part: Json = serde_json::from_str(&text).ok()?;
    if part["exe"] != identity {
        return None;
    }
    if part["pairs"] != serde_json::json!(chunk) {
        return None;
    }
    let rows = part["rows"].as_array()?;
    (rows.len() == chunk.len()).then(|| rows.clone())
}

/// The outcomes of `chunk`, from worker processes.
fn run_chunk(exe: &Path, chunk: &[(String, String)], watchdog: Duration) -> Vec<Json> {
    let mut outcomes: Vec<Json> = Vec::with_capacity(chunk.len());
    while outcomes.len() < chunk.len() {
        let pending = &chunk[outcomes.len()..];
        let (mut finished, ending) = run_worker(exe, pending, watchdog);
        outcomes.append(&mut finished);
        match ending {
            Ending::Finished => {}
            // The query the worker was on is the one that went wrong.
            Ending::TimedOut => outcomes.push(serde_json::json!(["timeout"])),
            Ending::Died(how) => outcomes.push(serde_json::json!(["crash", how])),
        }
    }
    outcomes
}

enum Ending {
    /// The worker answered every query it was given.
    Finished,
    /// It was silent for `WATCHDOG` and was killed.
    TimedOut,
    /// It exited early; how.
    Died(String),
}

/// Runs `pending` in one worker: the outcomes it printed, and how it ended.
fn run_worker(exe: &Path, pending: &[(String, String)], watchdog: Duration) -> (Vec<Json>, Ending) {
    let mut child = Command::new(exe)
        .arg("outcomes-worker")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn a worker");
    let input = serde_json::to_string(pending).expect("serialise");
    let mut stdin = child.stdin.take().expect("stdin");
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(input.as_bytes());
    });
    let stdout = child.stdout.take().expect("stdout");
    // The worker's last stderr line, for the message of a crash.
    let stderr = child.stderr.take().expect("stderr");
    let last_error = std::thread::spawn(move || {
        let mut last = String::new();
        for line in BufReader::new(stderr).lines() {
            let Ok(line) = line else { break };
            if !line.trim().is_empty() {
                last = line;
            }
        }
        last
    });
    let (sender, receiver) = mpsc::channel::<String>();
    let reader = std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            match line {
                Ok(line) => {
                    if sender.send(line).is_err() {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
    });
    let mut outcomes: Vec<Json> = Vec::new();
    let ending = loop {
        if outcomes.len() == pending.len() {
            break Ending::Finished;
        }
        match receiver.recv_timeout(watchdog) {
            Ok(line) => match serde_json::from_str(&line) {
                Ok(outcome) => outcomes.push(outcome),
                Err(_) => {
                    // A line cut short by the worker's death.
                    let _ = child.kill();
                    let _ = child.wait();
                    let how = died_message("worker died mid-line".to_string(), last_error);
                    return (outcomes, Ending::Died(how));
                }
            },
            Err(mpsc::RecvTimeoutError::Timeout) => {
                let _ = child.kill();
                break Ending::TimedOut;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                let status = child.wait().expect("wait");
                let how = died_message(format!("worker died: {status}"), last_error);
                return (outcomes, Ending::Died(how));
            }
        }
    };
    let _ = child.wait();
    // The helper threads end by themselves when the worker's pipes close.
    drop((writer, reader));
    (outcomes, ending)
}

/// `how`, with the last line the worker wrote to stderr, truncated.
fn died_message(how: String, last_error: std::thread::JoinHandle<String>) -> String {
    let last = last_error.join().unwrap_or_default();
    let last: String = last.chars().take(200).collect();
    if last.is_empty() {
        how
    } else {
        format!("{how}: {last}")
    }
}

/// Makes the worker die with its parent.
fn die_with_parent() {
    // SAFETY: `prctl` with `PR_SET_PDEATHSIG` only sets a signal for this process.
    unsafe {
        libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
    }
}

/// The hidden subcommand: reads `[catalog, query]` pairs as JSON on stdin and
/// prints each query's outcome as one JSON line.
pub fn worker() -> ExitCode {
    let parent = std::os::unix::process::parent_id();
    die_with_parent();
    // The parent may have died before the signal was set.
    if std::os::unix::process::parent_id() != parent {
        return ExitCode::FAILURE;
    }
    let mut input = String::new();
    std::io::stdin()
        .read_to_string(&mut input)
        .expect("read stdin");
    let pairs: Vec<(String, String)> = serde_json::from_str(&input).expect("pairs as JSON");
    // A panic is a crash outcome, not noise on stderr.
    std::panic::set_hook(Box::new(|_| {}));
    crate::with_big_stack(move || {
        let mut out = std::io::stdout().lock();
        for (catalog, query) in pairs {
            let outcome = match catch_unwind(AssertUnwindSafe(|| outcome(&catalog, &query))) {
                Ok(outcome) => outcome,
                Err(panic) => {
                    serde_json::json!(["crash", format!("panic: {}", panic_text(&*panic))])
                }
            };
            writeln!(out, "{outcome}").expect("write stdout");
            out.flush().expect("flush stdout");
        }
    });
    ExitCode::SUCCESS
}

fn panic_text(panic: &(dyn std::any::Any + Send)) -> String {
    if let Some(message) = panic.downcast_ref::<String>() {
        message.clone()
    } else if let Some(message) = panic.downcast_ref::<&str>() {
        (*message).to_string()
    } else {
        "a panic".to_string()
    }
}

/// What one query does on the named catalog (`querydiff.py`'s `outcome`).
pub fn outcome(catalog_name: &str, query: &str) -> Json {
    let schema = catalogs()
        .get(catalog_name)
        .unwrap_or_else(|| panic!("no catalog {catalog_name:?}"));
    // Parse and build; a failure there is the outcome. An unsupported error
    // is an annotation error to every outside consumer.
    let ast = match parse(query) {
        Ok(ast) => ast,
        Err(error) => return serde_json::json!(["parse", format_error(&error, query)]),
    };
    let built = match Builder::new(schema, functions(), types()).build(&ast) {
        Ok(built) => built,
        Err(error) => return serde_json::json!(["error", format_error(&error, query)]),
    };
    // What the playground shows: hovers, then the root type with the hovers'
    // formatter, and the plan graph with a formatter of its own.
    let mut formatter = TypeFormatter::new();
    let hovers: Vec<Json> = typed_spans(&ast, &built)
        .into_iter()
        .map(|(span, ty)| serde_json::json!([format!("{span:?}"), formatter.format(&ty)]))
        .collect();
    let graph = plan_graph(
        &built.plan,
        built.root,
        |node| built.source_span(node),
        &mut TypeFormatter::new(),
    );
    let graph = python_json(&graph);
    // Execute; a run-time error is part of an `ok` outcome.
    let root_type = built.plan.ty(built.root);
    let value = match Executor::new(schema).execute(&built.plan, built.root) {
        Ok(value) => py_repr(&value, root_type),
        Err(error) => format!("run-time error: {error}"),
    };
    let type_text = formatter.format(root_type);
    let plan_text = format_lqp(&built.plan, built.root, &mut TypeFormatter::new());
    serde_json::json!(["ok", type_text, plan_text, hovers, graph, value])
}

/// Python's `repr` of a query result: a struct is a dict in type order,
/// a list a list, `None`, `True`, `False`, floats by `repr`, text by `repr`.
pub fn py_repr(value: &Value, ty: &NqlType) -> String {
    let mut out = String::new();
    write_repr(&mut out, value, ty);
    out
}

fn write_repr(out: &mut String, value: &Value, ty: &NqlType) {
    match (value, &ty.kind) {
        (Value::Null, _) => out.push_str("None"),
        (Value::List(items), Kind::List(list)) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push_str(", ");
                }
                write_repr(out, item, &list.item);
            }
            out.push(']');
        }
        (Value::Struct(values), Kind::Struct(struct_type)) => {
            out.push('{');
            for (index, (field, value)) in struct_type.fields.iter().zip(values).enumerate() {
                if index > 0 {
                    out.push_str(", ");
                }
                out.push_str(&py_repr_str(&field.name));
                out.push_str(": ");
                write_repr(out, value, &field.ty);
            }
            out.push('}');
        }
        (Value::Bool(b), _) => out.push_str(if *b { "True" } else { "False" }),
        (Value::Int(n), _) => {
            let _ = write!(out, "{n}");
        }
        (Value::Float(x), _) => out.push_str(&format_float(*x)),
        (Value::Text(text), _) => out.push_str(&py_repr_str(text)),
        (Value::Type(t), _) => write_type_repr(out, t),
        (other, _) => panic!("cannot write {other:?} as a Python repr"),
    }
}

/// Python's `repr` of a `TypeValue`.
fn write_type_repr(out: &mut String, value: &TypeValue) {
    out.push_str("TypeValue(kind=");
    match &value.kind {
        TypeKind::Primitive(p) => {
            let _ = write!(out, "PrimitiveType(name={})", py_repr_str(p.name()));
        }
        TypeKind::Struct(fields) => {
            out.push_str("StructKind(fields=(");
            for (name, field) in fields {
                let _ = write!(out, "({}, ", py_repr_str(name));
                write_type_repr(out, field);
                out.push_str("), ");
            }
            out.push_str("))");
        }
        TypeKind::List(item) => {
            out.push_str("ListKind(item=");
            write_type_repr(out, item);
            out.push(')');
        }
    }
    let optional = if value.optional { "True" } else { "False" };
    let _ = write!(out, ", optional={optional})");
}

/// Python's `json.dumps(value, sort_keys=True)`: keys sorted by code point at
/// every level, `", "` and `": "` separators, `ensure_ascii`.
pub fn python_json(value: &Json) -> String {
    let mut out = String::new();
    write_json(&mut out, value);
    out
}

fn write_json(out: &mut String, value: &Json) {
    match value {
        Json::Null => out.push_str("null"),
        Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Json::Number(n) => {
            let _ = write!(out, "{n}");
        }
        Json::String(text) => write_json_text(out, text),
        Json::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push_str(", ");
                }
                write_json(out, item);
            }
            out.push(']');
        }
        Json::Object(map) => {
            let mut entries: Vec<(&String, &Json)> = map.iter().collect();
            entries.sort_by(|a, b| a.0.cmp(b.0));
            out.push('{');
            for (index, (key, item)) in entries.into_iter().enumerate() {
                if index > 0 {
                    out.push_str(", ");
                }
                write_json_text(out, key);
                out.push_str(": ");
                write_json(out, item);
            }
            out.push('}');
        }
    }
}

/// Python's `json.dumps(text)` with `ensure_ascii`.
fn write_json_text(out: &mut String, text: &str) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            ' '..='~' => out.push(c),
            c => {
                let mut units = [0u16; 2];
                for unit in c.encode_utf16(&mut units) {
                    let _ = write!(out, "\\u{unit:04x}");
                }
            }
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn python_json_sorts_keys_and_escapes() {
        let value =
            serde_json::json!({"b": [1, true, null], "a": "é😀\u{7f}\"", "c": {"z": 1, "y": []}});
        assert_eq!(
            python_json(&value),
            r#"{"a": "\u00e9\ud83d\ude00\u007f\"", "b": [1, true, null], "c": {"y": [], "z": 1}}"#
        );
    }

    /// A worker that is a shell script: it answers the first query, then
    /// does what `then` says.
    fn fake_worker(name: &str, then: &str) -> PathBuf {
        let path =
            std::env::temp_dir().join(format!("nql-fake-worker-{}-{name}", std::process::id()));
        std::fs::write(
            &path,
            format!("#!/bin/sh\ncat > /dev/null\necho '[\"ok\"]'\n{then}\n"),
        )
        .expect("write the script");
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        path
    }

    fn queries(n: usize) -> Vec<(String, String)> {
        (0..n)
            .map(|i| ("university".to_string(), format!("{i}")))
            .collect()
    }

    #[test]
    fn a_silent_worker_is_a_timeout() {
        let exe = fake_worker("hang", "sleep 30");
        let (done, ending) = run_worker(&exe, &queries(3), Duration::from_millis(500));
        assert_eq!(done, vec![serde_json::json!(["ok"])]);
        assert!(matches!(ending, Ending::TimedOut));
    }

    #[test]
    fn a_dying_worker_is_a_crash_and_the_chunk_goes_on() {
        let exe = fake_worker("die", "kill -ABRT $$");
        let outcomes = run_chunk(&exe, &queries(2), Duration::from_secs(5));
        assert_eq!(outcomes.len(), 2);
        assert_eq!(outcomes[0], serde_json::json!(["ok"]));
        assert_eq!(outcomes[1][0], "crash");
    }

    #[test]
    fn a_worker_dying_mid_line_is_a_crash() {
        let exe = fake_worker("midline", "printf '[\"ok'; echo boom >&2");
        let outcomes = run_chunk(&exe, &queries(2), Duration::from_secs(5));
        assert_eq!(outcomes.len(), 2);
        assert_eq!(outcomes[0], serde_json::json!(["ok"]));
        assert_eq!(outcomes[1][0], "crash");
        assert!(outcomes[1][1].as_str().unwrap().contains("boom"));
    }

    #[test]
    fn a_part_is_reused_only_for_the_same_queries_and_executable() {
        let path = std::env::temp_dir().join(format!("nql-part-{}.json", std::process::id()));
        let chunk = queries(2);
        let rows = vec![serde_json::json!(["ok"]), serde_json::json!(["ok"])];
        let part = serde_json::json!({"exe": "a", "pairs": chunk, "rows": rows});
        std::fs::write(&path, part.to_string()).expect("write");
        assert_eq!(read_part(&path, &chunk, "a"), Some(rows));
        assert_eq!(read_part(&path, &chunk, "b"), None);
        let mut other = chunk.clone();
        other[1].1 = "changed".to_string();
        assert_eq!(read_part(&path, &other, "a"), None);
        // The old format, a bare array of the right length.
        std::fs::write(&path, "[[\"ok\"], [\"ok\"]]").expect("write");
        assert_eq!(read_part(&path, &chunk, "a"), None);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn outcome_kinds() {
        assert_eq!(outcome("university", "1 +")[0], "parse");
        assert_eq!(outcome("university", "nope")[0], "error");
        let ok = outcome("university", "1 + 2");
        assert_eq!(ok[0], "ok");
        assert_eq!(ok[1], "int");
        assert_eq!(ok[5], "3");
    }
}
