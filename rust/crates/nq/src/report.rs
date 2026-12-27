//! A query's error: the fact, what is there instead, and the query with the
//! place underlined.

use nql::syntax::names;
use std::borrow::Cow;
use std::path::Path;

use nql::session::{Error, ErrorKind};
use nql::syntax::span::Span;

use crate::failure::Failure;
use crate::workspace::Workspace;

/// How many names a line lists.
const LISTED: usize = 12;

/// The number of edits between two names, with a swap of neighbours as one.
pub fn distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().flat_map(char::to_lowercase).collect();
    let b: Vec<char> = b.chars().flat_map(char::to_lowercase).collect();
    let mut rows = vec![vec![0; b.len() + 1]; a.len() + 1];
    for (i, row) in rows.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, cell) in rows[0].iter_mut().enumerate() {
        *cell = j;
    }
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let change = usize::from(a[i - 1] != b[j - 1]);
            let mut best = (rows[i - 1][j - 1] + change)
                .min(rows[i - 1][j] + 1)
                .min(rows[i][j - 1] + 1);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                best = best.min(rows[i - 2][j - 2] + 1);
            }
            rows[i][j] = best;
        }
    }
    rows[a.len()][b.len()]
}

/// Whether `other` is close enough to `name` to be what was meant.
fn close(name: &str, other: &str) -> bool {
    let allowed = (name.chars().count() / 3).clamp(1, 3);
    let part = name.len() >= 3 && (other.starts_with(name) || name.starts_with(other));
    distance(name, other) <= allowed || (part && other.len() >= 3)
}

/// `names` with those close to `name` first, shortened.
pub fn list(name: &str, names: &[String]) -> String {
    let mut ordered: Vec<&String> = names.iter().collect();
    ordered.sort_by_key(|other| {
        if close(name, other) {
            (0, distance(name, other))
        } else {
            (1, 0)
        }
    });
    let more = ordered.len() > LISTED;
    let mut text: Vec<Cow<str>> = ordered
        .iter()
        .take(LISTED)
        .map(|s| names::quoted(s))
        .collect();
    if more {
        text.push("…".into());
    }
    text.join(", ")
}

/// The text a span covers.
fn spanned(query: &str, span: Span) -> String {
    query
        .chars()
        .skip(span.start)
        .take(span.end - span.start)
        .collect()
}

/// The quoted name in a message such as `name 'x' not in scope`.
fn quoted(message: &str) -> Option<&str> {
    message.split('\'').nth(1)
}

/// The first bracket or quote of `query` that is not closed.
fn unclosed(query: &str) -> Option<String> {
    crate::repl::open_at(query)
        .map(|(bracket, column)| format!("the {bracket} at column {column} is not closed"))
}

/// What else there is to say about `error`, each a line.
fn notes(workspace: &Workspace, query: &str, error: &Error) -> Vec<String> {
    let mut notes = Vec::new();
    if let Some(note) = &error.note {
        notes.push(note.to_string());
    }
    let missing = quoted(&error.message);
    let scope = error.message.ends_with("not in scope");
    if scope || error.message.starts_with("no field") {
        let name = missing.unwrap_or_default();
        let mut names = error.names.to_vec();
        // The stem and `it` are one input; a configured source not yet opened
        // is in scope too.
        if scope {
            for other in workspace.configured_names() {
                if !names.contains(&other) {
                    names.push(other);
                }
            }
        }
        if names.is_empty() {
            notes.push(
                "nothing is open: name an input after the query, - for standard input".to_string(),
            );
        } else {
            let label = if scope { "names here" } else { "fields here" };
            notes.push(format!("{label}: {}", list(name, &names)));
        }
        if scope && name == "null" {
            notes
                .push("there is no null literal: has_value(x) says whether x is there".to_string());
        }
        if scope && workspace.has_inputs() && is_piped() {
            notes.push("standard input is read where it is an input, written -".to_string());
        } else if scope && workspace.has_config() && is_piped() {
            notes.push("standard input is read as it, or written -".to_string());
        }
        if scope && workspace.session.functions().function(name).is_some() {
            notes.push(format!("'{name}' is a function, called as {name}(…)"));
        }
    }
    if error.message.starts_with("unknown function") {
        let name = missing.unwrap_or_default();
        let near: Vec<String> = workspace
            .session
            .functions()
            .functions
            .keys()
            .filter(|f| close(name, f))
            .cloned()
            .collect();
        match near.is_empty() {
            true => notes.push("nq functions lists them".to_string()),
            false => notes.push(format!("functions like it: {}", list(name, &near))),
        }
    }
    if error.kind == ErrorKind::Parse {
        let at = error.span.map(|span| spanned(query, span));
        let at = at.unwrap_or_default();
        if at.starts_with('\'') {
            notes.push("a text is written with double quotes: \"…\"".to_string());
        } else if query.contains("==") {
            notes.push("equality is written =".to_string());
        } else if query.contains("&&") || query.contains("||") {
            notes.push("the boolean operators are written and, or, not".to_string());
        } else if query
            .trim_start()
            .to_ascii_lowercase()
            .starts_with("select ")
        {
            notes.push("NQL has no select: customers.{name} picks fields".to_string());
        } else if let Some(open) = unclosed(query) {
            notes.push(open);
        }
    }
    if error.message.contains("takes no dynamic value") {
        notes.push("or give the input a type: INPUT?infer=true reads one from its rows".into());
    }
    notes
}

/// An error inside a configured query, reported where it is: in its own text.
/// `seen` are the queries on the way, which may name each other.
fn in_named(workspace: &Workspace, error: &Error, seen: &mut Vec<String>) -> Option<Failure> {
    let name = error
        .message
        .strip_prefix("in query '")?
        .split('\'')
        .next()?;
    if seen.iter().any(|other| other == name) {
        return None;
    }
    seen.push(name.to_string());
    let config = workspace.config.as_ref()?;
    let entry = config.queries.get(name)?;
    let inner = workspace.session.prepare(&entry.value).err()?;
    let code = Failure::code_of(&inner);
    let inner = described(workspace, &entry.value, inner, seen);
    let mut outer = config.fail(entry.line, &format!("queries.{name}"), inner.message);
    outer.code = code;
    Some(outer)
}

pub fn failure(workspace: &Workspace, query: &str, error: Error) -> Failure {
    described(workspace, query, error, &mut Vec::new())
}

fn described(workspace: &Workspace, query: &str, error: Error, seen: &mut Vec<String>) -> Failure {
    if let Some(failure) = in_named(workspace, &error, seen) {
        return failure;
    }
    let mut message = error.message.clone();
    for note in notes(workspace, query, &error) {
        message.push('\n');
        message.push_str(&note);
    }
    if let Some(snippet) = error.snippet() {
        message.push_str("\n\n");
        message.push_str(&snippet.replace(" (empty span)", ""));
    }
    if Path::new(query).is_file() {
        message.push_str(&format!(
            "\n\n'{query}' is a file, and the query comes first: nq it {query}"
        ));
    }
    Failure {
        code: Failure::code_of(&error),
        message,
        cause: error.cause,
    }
}

/// Whether another command's output is piped in.
fn is_piped() -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileTypeExt;
        std::fs::metadata("/dev/stdin").is_ok_and(|m| m.file_type().is_fifo())
    }
    #[cfg(not(unix))]
    false
}
