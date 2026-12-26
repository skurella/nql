//! A query's rows as they are asked for: run inline, or on a thread of its own
//! where a client takes them a few at a time.

use std::collections::VecDeque;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::mpsc::{sync_channel, Receiver};
use std::sync::Arc;
use std::thread;

use nql::package::Run;
use nql::session::{Error, ErrorKind, Prepared, Session};
use nql::types::value::Value;

use crate::protocol::ErrorReply;
use crate::server::STACK_BYTES;

/// Runs `work`, giving a panic as an error of this server.
pub fn guard<T>(work: impl FnOnce() -> T) -> Result<T, ErrorReply> {
    catch_unwind(AssertUnwindSafe(work)).map_err(|panic| {
        let message = panic
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| panic.downcast_ref::<&str>().copied())
            .unwrap_or("panic");
        ErrorReply::new("XX000", format!("internal error: {message}"))
    })
}

/// `query`, typed and planned.
pub fn prepare(session: &Session, query: &str) -> Result<Prepared, ErrorReply> {
    guard(|| session.prepare(query))?.map_err(|error| reply(&error, query))
}

/// An NQL error as Postgres's, where `query` is the text the client sent.
pub fn reply(error: &Error, query: &str) -> ErrorReply {
    let code = match error.kind {
        ErrorKind::Parse => "42601",
        ErrorKind::Annotation => "42000",
        ErrorKind::Unsupported => "0A000",
        ErrorKind::Execution => "22000",
        ErrorKind::Package => "58000",
        ErrorKind::Session => "42704",
    };
    let mut reply = ErrorReply::new(code, &error.message);
    match (&error.span, &error.source) {
        (Some(span), Some(source)) if source == query => reply.position = Some(span.start + 1),
        // In a named query: the position is not in what was sent.
        (Some(_), Some(_)) => reply.detail = Some(error.report()),
        _ => {}
    }
    // What the error knows beside its message: the types, the names there are.
    let names = (!error.names.is_empty()).then(|| {
        let shown = error.names.iter().take(12).map(String::as_str);
        format!("names here: {}", shown.collect::<Vec<_>>().join(", "))
    });
    let note = error.note.as_deref().map(str::to_string);
    let hints: Vec<String> = note.into_iter().chain(names).collect();
    reply.hint = (!hints.is_empty()).then(|| hints.join("\n"));
    reply
}

type Batch = Result<Vec<Value>, ErrorReply>;

/// Gives each batch of `prepared`, the plan of `query`, to `take` until it
/// says to stop.
pub fn each_batch(
    prepared: &Prepared,
    query: &str,
    run: &Run,
    mut take: impl FnMut(Batch) -> bool,
) {
    let mut batches = prepared.batches_in(run.clone());
    loop {
        let batch = match guard(|| batches.next()) {
            Ok(None) => return,
            // A cancelled run fails in many ways; it is one to the client.
            Ok(Some(Err(_))) if run.is_cancelled() => Err(ErrorReply::cancelled()),
            Ok(Some(batch)) => batch.map_err(|error| reply(&error, query)),
            Err(panic) => Err(panic),
        };
        let failed = batch.is_err();
        if !take(batch) || failed {
            return;
        }
    }
}

/// The batches of a query that runs on its own thread, one ahead of the
/// client at most.
pub struct Cursor {
    batches: Receiver<Batch>,
    run: Run,
    /// Rows received and not yet given.
    pub rows: VecDeque<Value>,
}

impl Cursor {
    pub fn start(prepared: Arc<Prepared>, query: Arc<str>, run: Run) -> Result<Cursor, ErrorReply> {
        let (sender, receiver) = sync_channel(0);
        let in_run = run.clone();
        thread::Builder::new()
            .stack_size(STACK_BYTES)
            .spawn(move || {
                each_batch(&prepared, &query, &in_run, |batch| {
                    sender.send(batch).is_ok()
                })
            })
            .map_err(|error| ErrorReply::new("53000", error.to_string()))?;
        Ok(Cursor {
            batches: receiver,
            run,
            rows: VecDeque::new(),
        })
    }

    pub fn run(&self) -> &Run {
        &self.run
    }

    /// The next batch, None at the end.
    pub fn next_batch(&mut self) -> Option<Batch> {
        self.batches.recv().ok()
    }
}

impl Drop for Cursor {
    fn drop(&mut self) {
        self.run.cancel();
    }
}
