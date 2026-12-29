//! `nql-conformance outcomes QUERIES.json OUT.json`: what each generated query
//! does, in the form `python/tools/querydiff.py`'s `outcome` records.
//!
//! The input is `querydiff.py generate`'s JSON list of `[catalog, query]`; the
//! output is a list of `[catalog, query, outcome]` rows, where the outcome is
//! `["parse", text]`, `["error", text]`,
//! `["ok", type, plan, hovers, graph, value]`, `["crash", message]` or
//! `["timeout"]`.
//!
//! Queries run in chunks in worker child processes (this executable, re-spawned
//! with a hidden subcommand), so a stack overflow or an abort loses no more
//! than the query that caused it. A worker prints one outcome line per query;
//! the parent kills a worker that is silent for `WATCHDOG` (the query it was
//! running is a `["timeout"]`), and records a worker that dies on its own as a
//! `["crash", ...]` of the query it was running. Each chunk's rows are written
//! to `OUT.json.parts/` as soon as the chunk is done, together with the chunk's
//! queries and the identities of the worker executable and of `corpus.json`,
//! whose catalogs the queries run on. A rerun skips the chunks already written
//! for the same queries and identities, but for those with a timeout, which a
//! busy machine may give. The parts directory goes once `OUT.json` is written.

use std::any::Any;
use std::fmt::Write as _;
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use nql::exec::Executor;
use nql::plan::builder::Builder;
use nql::plan::format::format_lqp;
use nql::syntax::error_format::format_error;
use nql::syntax::literal_text::format_float;
use nql::syntax::parser::parse;
use nql::syntax::pychar::py_repr_str;
use nql::tooling::{plan_graph, typed_spans};
use nql::types::nql_type::{Kind, NqlType};
use nql::types::type_text::TypeFormatter;
use nql::types::value::{Scalar, TypeValue, TypeValueKind, Value};
use serde_json::{Value as Json, json};

use crate::describe::{catalogs, with_big_stack};
use crate::repository_root;

/// The hidden subcommand a worker process is started with.
pub const WORKER_COMMAND: &str = "outcomes-worker";

/// Queries per worker process.
const CHUNK: usize = 200;
/// How long a worker may take on one query.
const WATCHDOG: Duration = Duration::from_secs(10);

/// A catalog's name and a query to run on it.
type Query = (String, String);

/// Writes to `out` the outcome of every query in the file `queries`.
pub fn run(queries: &Path, out: &Path) {
    let text = fs::read_to_string(queries).unwrap_or_else(|e| panic!("{}: {e}", queries.display()));
    let pairs: Vec<Query> =
        serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", queries.display()));
    let mut parts = out.as_os_str().to_owned();
    parts.push(".parts");
    let parts = PathBuf::from(parts);
    fs::create_dir_all(&parts).expect("create the parts directory");
    let executable = std::env::current_exe().expect("the current executable");
    let corpus = repository_root().join("rust/corpus/corpus.json");
    let identity = format!("{} {}", identity_of(&executable), identity_of(&corpus));

    // Each chunk's outcomes, from an earlier run's part or from workers.
    let mut rows: Vec<Json> = Vec::with_capacity(pairs.len());
    for (index, chunk) in pairs.chunks(CHUNK).enumerate() {
        let part = parts.join(format!("chunk-{index:06}.json"));
        let outcomes = read_part(&part, chunk, &identity).unwrap_or_else(|| {
            let outcomes = run_chunk(&executable, chunk, WATCHDOG);
            write_part(&part, chunk, &identity, &outcomes);
            outcomes
        });
        for ((catalog, query), outcome) in chunk.iter().zip(outcomes) {
            rows.push(json!([catalog, query, outcome]));
        }
    }

    fs::write(out, Json::Array(rows).to_string()).expect("write the output");
    fs::remove_dir_all(&parts).expect("remove the parts directory");
}

/// Which version of the file at `path` a part's outcomes came from: path, mtime
/// and size.
fn identity_of(path: &Path) -> String {
    let metadata = fs::metadata(path).expect("stat a file the outcomes come from");
    let modified = metadata.modified().expect("the file's mtime");
    let since = modified
        .duration_since(std::time::UNIX_EPOCH)
        .expect("an mtime after 1970");
    format!("{}:{}:{}", path.display(), since.as_nanos(), metadata.len())
}

/// Writes a chunk's part, complete or not at all.
fn write_part(path: &Path, chunk: &[Query], identity: &str, outcomes: &[Json]) {
    let part = json!({"identity": identity, "queries": chunk, "outcomes": outcomes});
    let temporary = path.with_extension("tmp");
    fs::write(&temporary, part.to_string()).expect("write a part");
    fs::rename(&temporary, path).expect("rename a part");
}

/// The outcomes of a chunk written earlier, if the file holds this chunk's
/// queries, run from the same files, and no timeout.
fn read_part(path: &Path, chunk: &[Query], identity: &str) -> Option<Vec<Json>> {
    let text = fs::read_to_string(path).ok()?;
    let part: Json = serde_json::from_str(&text).ok()?;
    if part["identity"] != identity {
        return None;
    }
    if part["queries"] != json!(chunk) {
        return None;
    }
    let outcomes = part["outcomes"].as_array()?;
    if outcomes.contains(&json!(["timeout"])) {
        return None;
    }
    (outcomes.len() == chunk.len()).then(|| outcomes.clone())
}

/// The outcomes of `chunk`, from worker processes.
fn run_chunk(executable: &Path, chunk: &[Query], watchdog: Duration) -> Vec<Json> {
    let mut outcomes: Vec<Json> = Vec::with_capacity(chunk.len());
    while outcomes.len() < chunk.len() {
        let pending = &chunk[outcomes.len()..];
        let (mut finished, ending) = run_worker(executable, pending, watchdog);
        outcomes.append(&mut finished);

        // The query the worker was on is the one that went wrong.
        match ending {
            Ending::Finished => {}
            Ending::TimedOut => outcomes.push(json!(["timeout"])),
            Ending::Died(how) => outcomes.push(json!(["crash", how])),
        }
    }
    outcomes
}

/// How a worker process ended.
enum Ending {
    /// It answered every query it was given.
    Finished,
    /// It was silent for the watchdog's time and was killed.
    TimedOut,
    /// It exited early; how.
    Died(String),
}

/// Runs `pending` in one worker: the outcomes it printed, and how it ended.
fn run_worker(executable: &Path, pending: &[Query], watchdog: Duration) -> (Vec<Json>, Ending) {
    let mut child = Command::new(executable)
        .arg(WORKER_COMMAND)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn a worker");

    // Threads feed the queries and drain both pipes, so no pipe fills up.
    let input = json!(pending).to_string();
    let mut stdin = child.stdin.take().expect("stdin");
    // A worker that died early has closed the pipe; its ending says so.
    thread::spawn(move || stdin.write_all(input.as_bytes()));
    let stderr = child.stderr.take().expect("stderr");
    let last_error = thread::spawn(move || {
        let lines = BufReader::new(stderr).lines().map_while(Result::ok);
        lines.filter(|line| !line.trim().is_empty()).last()
    });
    let stdout = child.stdout.take().expect("stdout");
    let (sender, receiver) = mpsc::channel::<String>();
    thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if sender.send(line).is_err() {
                break;
            }
        }
    });

    // One line per query, each within the watchdog's time.
    let mut outcomes: Vec<Json> = Vec::new();
    let how = loop {
        if outcomes.len() == pending.len() {
            child.wait().expect("wait for a worker");
            return (outcomes, Ending::Finished);
        }
        match receiver.recv_timeout(watchdog) {
            Ok(line) => match serde_json::from_str(&line) {
                Ok(outcome) => outcomes.push(outcome),
                // A line cut short by the worker's death.
                Err(_) => break "worker died mid-line".to_string(),
            },
            Err(mpsc::RecvTimeoutError::Timeout) => {
                child.kill().expect("kill a worker");
                child.wait().expect("wait for a worker");
                return (outcomes, Ending::TimedOut);
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                let status = child.wait().expect("wait for a worker");
                break format!("worker died: {status}");
            }
        }
    };

    // The worker died: say how, with its last line on stderr.
    let _ = child.kill();
    child.wait().expect("wait for a worker");
    let last = last_error.join().expect("the stderr reader");
    let message = match last {
        Some(last) => format!("{how}: {}", last.chars().take(200).collect::<String>()),
        None => how,
    };
    (outcomes, Ending::Died(message))
}

/// Makes this process die with its parent.
fn die_with_parent() {
    // SAFETY: `prctl` with `PR_SET_PDEATHSIG` only sets a signal for this process.
    unsafe {
        libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
    }
}

/// The hidden subcommand: reads `[catalog, query]` pairs as JSON on stdin and
/// prints each query's outcome as one JSON line.
pub fn work() {
    let parent = std::os::unix::process::parent_id();
    die_with_parent();
    // The parent may have died before the signal was set.
    if std::os::unix::process::parent_id() != parent {
        return;
    }
    let mut input = String::new();
    io::stdin().read_to_string(&mut input).expect("read stdin");
    let pairs: Vec<Query> = serde_json::from_str(&input).expect("pairs as JSON");

    // A panic is a crash outcome, not noise on stderr.
    std::panic::set_hook(Box::new(|_| {}));
    with_big_stack(move || {
        let mut out = io::stdout().lock();
        for (catalog, query) in pairs {
            let outcome = match catch_unwind(AssertUnwindSafe(|| outcome(&catalog, &query))) {
                Ok(outcome) => outcome,
                Err(panic) => json!(["crash", format!("panic: {}", panic_text(panic.as_ref()))]),
            };
            writeln!(out, "{outcome}").expect("write stdout");
            out.flush().expect("flush stdout");
        }
    });
}

fn panic_text(panic: &(dyn Any + Send)) -> &str {
    if let Some(message) = panic.downcast_ref::<&str>() {
        return message;
    }
    match panic.downcast_ref::<String>() {
        Some(message) => message,
        None => "with no message",
    }
}

/// What one query does on the catalog named `catalog`.
pub fn outcome(catalog: &str, query: &str) -> Json {
    let catalogs = catalogs();
    let schema = catalogs.schema(catalog);

    // Parse and build; a failure there is the outcome. An unsupported error
    // is an annotation error to every consumer outside the planner.
    let ast = match parse(query) {
        Ok(ast) => ast,
        Err(error) => return json!(["parse", format_error(&error, query)]),
    };
    let builder = Builder::new(schema, &catalogs.functions, &catalogs.types);
    let built = match builder.build(&ast) {
        Ok(built) => built,
        Err(error) => return json!(["error", format_error(&error, query)]),
    };

    // What the playground shows: hovers, then the root type with the hovers'
    // formatter, and the plan graph with a formatter of its own.
    let mut formatter = TypeFormatter::default();
    let hovers: Vec<Json> = typed_spans(&ast, &built)
        .into_iter()
        .map(|(span, nql_type)| {
            let span = format!("[{}:{}]", span.start, span.end);
            json!([span, formatter.format(&nql_type)])
        })
        .collect();
    let graph = plan_graph(
        &built.plan,
        built.root,
        |node| built.source_span(node),
        &mut TypeFormatter::default(),
    );

    // Execute, checking each node's value against its type; a run-time error
    // is part of an `ok` outcome.
    let root_type = built.plan.output_type(built.root);
    let executor = Executor::checked(schema, &catalogs.types);
    let value = match executor.execute(&built.plan, built.root) {
        Ok(value) => py_repr(&value, root_type),
        Err(error) => format!("run-time error: {}", error.0),
    };

    let type_text = formatter.format(root_type);
    let plan_text = format_lqp(&built.plan, built.root, &mut TypeFormatter::default());
    json!([
        "ok",
        type_text,
        plan_text,
        hovers,
        python_json(&graph),
        value
    ])
}

/// Python's `repr` of a query's result: a struct is a dict in type order, a
/// type value its dataclass' `repr`.
fn py_repr(value: &Value, nql_type: &NqlType) -> String {
    let mut out = String::new();
    write_repr(&mut out, value, nql_type);
    out
}

fn write_repr(out: &mut String, value: &Value, nql_type: &NqlType) {
    match (value, &nql_type.kind) {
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
            for (index, (field, value)) in struct_type.fields.iter().zip(values.iter()).enumerate()
            {
                if index > 0 {
                    out.push_str(", ");
                }
                out.push_str(&py_repr_str(&field.name));
                out.push_str(": ");
                write_repr(out, value, &field.field_type);
            }
            out.push('}');
        }
        (Value::Scalar(scalar), Kind::Primitive(_)) => match scalar {
            Scalar::Bool(true) => out.push_str("True"),
            Scalar::Bool(false) => out.push_str("False"),
            Scalar::Int(n) => {
                let _ = write!(out, "{n}");
            }
            Scalar::Float(x) => out.push_str(&format_float(*x)),
            Scalar::Text(text) => out.push_str(&py_repr_str(text)),
            Scalar::Type(type_value) => write_type_repr(out, type_value),
        },
        _ => panic!("cannot write {value:?} as a value of its type"),
    }
}

fn write_type_repr(out: &mut String, type_value: &TypeValue) {
    out.push_str("TypeValue(kind=");
    match &type_value.kind {
        TypeValueKind::Primitive(primitive) => {
            let _ = write!(out, "PrimitiveType(name={})", py_repr_str(primitive.name()));
        }
        TypeValueKind::List(item) => {
            out.push_str("ListKind(item=");
            write_type_repr(out, item);
            out.push(')');
        }
    }
    let optional = if type_value.optional { "True" } else { "False" };
    let _ = write!(out, ", optional={optional})");
}

/// Python's `json.dumps(value, sort_keys=True)`: keys sorted by code point at
/// every level, `", "` and `": "` separators, `ensure_ascii`.
fn python_json(value: &Json) -> String {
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
    use std::os::unix::fs::PermissionsExt;

    use nql::types::nql_type::PrimitiveType;

    use super::*;

    #[test]
    fn python_json_sorts_keys_and_escapes() {
        let value = json!({"b": [1, true, null], "a": "é😀\u{7f}\"", "c": {"z": 1, "y": []}});

        assert_eq!(
            python_json(&value),
            r#"{"a": "\u00e9\ud83d\ude00\u007f\"", "b": [1, true, null], "c": {"y": [], "z": 1}}"#
        );
    }

    #[test]
    fn a_type_value_has_its_dataclass_repr() {
        let int = TypeValue {
            kind: TypeValueKind::Primitive(PrimitiveType::from_name("int")),
            optional: true,
        };
        let list = TypeValue {
            kind: TypeValueKind::List(Box::new(int)),
            optional: false,
        };
        let mut out = String::new();

        write_type_repr(&mut out, &list);

        assert_eq!(
            out,
            "TypeValue(kind=ListKind(item=TypeValue(kind=PrimitiveType(name='int'), \
             optional=True)), optional=False)"
        );
    }

    #[test]
    fn each_kind_of_outcome() {
        assert_eq!(outcome("university", "1 +")[0], "parse");
        assert_eq!(outcome("university", "nope")[0], "error");
        let ok = outcome("university", "{a: [1], b: int}");
        assert_eq!(ok[0], "ok");
        assert_eq!(
            ok[5],
            "{'a': [1], 'b': TypeValue(kind=PrimitiveType(name='int'), optional=False)}"
        );
        assert_eq!(
            outcome("university", "1 // 0")[5],
            "run-time error: division by zero"
        );
    }

    /// A worker that is a shell script: it answers the first query, then does
    /// what `then` says.
    fn fake_worker(name: &str, then: &str) -> PathBuf {
        let path =
            std::env::temp_dir().join(format!("nql-fake-worker-{}-{name}", std::process::id()));
        let script = format!("#!/bin/sh\ncat > /dev/null\necho '[\"ok\"]'\n{then}\n");
        fs::write(&path, script).expect("write the script");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod");
        path
    }

    fn queries(n: usize) -> Vec<Query> {
        (0..n)
            .map(|i| ("university".to_string(), format!("{i}")))
            .collect()
    }

    #[test]
    fn a_silent_worker_is_a_timeout() {
        let worker = fake_worker("hang", "exec sleep 30");

        let (done, ending) = run_worker(&worker, &queries(3), Duration::from_millis(500));

        assert_eq!(done, vec![json!(["ok"])]);
        assert!(matches!(ending, Ending::TimedOut));
    }

    #[test]
    fn a_dying_worker_is_a_crash_and_the_chunk_goes_on() {
        let worker = fake_worker("die", "kill -ABRT $$");

        let outcomes = run_chunk(&worker, &queries(2), Duration::from_secs(5));

        assert_eq!(outcomes.len(), 2);
        assert_eq!(outcomes[0], json!(["ok"]));
        assert_eq!(outcomes[1][0], "crash");
    }

    #[test]
    fn a_worker_dying_mid_line_is_a_crash() {
        let worker = fake_worker("midline", "printf '[\"ok'; echo boom >&2");

        let outcomes = run_chunk(&worker, &queries(2), Duration::from_secs(5));

        assert_eq!(outcomes.len(), 2);
        assert_eq!(outcomes[1][0], "crash");
        assert!(outcomes[1][1].as_str().unwrap().contains("boom"));
    }

    #[test]
    fn a_part_is_reused_only_for_the_same_queries_and_identity() {
        let path = std::env::temp_dir().join(format!("nql-part-{}.json", std::process::id()));
        let chunk = queries(2);
        let outcomes = vec![json!(["ok"]), json!(["ok"])];
        write_part(&path, &chunk, "a", &outcomes);
        let mut other = chunk.clone();
        other[1].1 = "changed".to_string();

        assert_eq!(read_part(&path, &chunk, "a"), Some(outcomes));
        assert_eq!(read_part(&path, &chunk, "b"), None);
        assert_eq!(read_part(&path, &other, "a"), None);

        write_part(&path, &chunk, "a", &[json!(["ok"]), json!(["timeout"])]);
        assert_eq!(read_part(&path, &chunk, "a"), None);

        fs::remove_file(&path).expect("remove the part");
    }
}
