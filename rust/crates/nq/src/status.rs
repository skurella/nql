//! `nq status`: what the views' states say, read beside `nq run`.

use std::time::UNIX_EPOCH;

use nql::package::redact;
use nql::session::{saved_types, Status, TableStatus};
use nql::types::value::Value;
use nql_json::{to_json, Style};

use crate::args::Args;
use crate::explain::text;
use crate::failure::{Failure, Result};
use crate::keep::say;
use crate::keep::set_aside;
use crate::live;
use crate::state::{self, Held};
use crate::views::{named, query_of, state_of};
use crate::workspace::Workspace;

pub fn status(args: &Args) -> Result<()> {
    let mut workspace = Workspace::new(args)?;
    let mut failed = false;
    for name in named(&workspace, &args.views)? {
        let gone = live::failed(&workspace, &name);
        match view(&mut workspace, &name) {
            Ok(mut said) => {
                if let Some(how) = gone {
                    // After the line that names the view.
                    let at = said.find('\n').map_or(said.len(), |at| at + 1);
                    let how: String = how.lines().map(|line| format!("  {line}\n")).collect();
                    said.insert_str(at, &how);
                }
                crate::emit(&redact(&said))?;
            }
            Err(failure) => {
                say(format!("{name}: {}", failure.message));
                if let Some(how) = gone {
                    say(format!("{name}: {}", how.trim_end()));
                }
                failed = true;
            }
        }
    }
    match failed {
        true => Err(Failure {
            code: crate::failure::SOURCE,
            message: String::new(),
            cause: None,
        }),
        false => Ok(()),
    }
}

fn view(workspace: &mut Workspace, name: &str) -> Result<String> {
    let config = workspace.config.as_ref().expect("views are configured");
    let query = query_of(config, name)?;
    let Some((place, key, line)) = state_of(config, name) else {
        return Ok(format!("{name}: keeps no state\n"));
    };
    let Some(Held { entries, file }) = state::read(workspace, &place, &key, line, name)? else {
        return Ok(format!("{name}: no state yet\n"));
    };
    workspace.remember(saved_types(&entries));
    let prepared = workspace.prepare(&query)?;
    match prepared.status(entries)? {
        Some(status) => Ok(said(name, &query, &status, file)),
        None => Ok(format!("{name}: no state yet\n")),
    }
}

/// `1.2 KB`.
fn size(bytes: u64) -> String {
    let units = ["B", "KB", "MB", "GB"];
    let mut size = bytes as f64;
    let mut unit = 0;
    while size >= 1000.0 && unit + 1 < units.len() {
        size /= 1000.0;
        unit += 1;
    }
    match unit {
        0 => format!("{bytes} B"),
        _ => format!("{size:.1} {}", units[unit]),
    }
}

fn position(value: &Value) -> String {
    let dynamic = nql::package::primitive(&nql::types::element::PrimitiveType::new("dynamic"));
    to_json(&dynamic, value, Style::Compact)
}

fn said(name: &str, query: &str, status: &Status, file: Option<u64>) -> String {
    let mut out = name.to_string();
    if let Some(written) = &status.written {
        let now = UNIX_EPOCH.elapsed().map_or(0, |since| since.as_secs());
        let ago = now.saturating_sub(u64::try_from(written.secs).unwrap_or(0));
        out.push_str(&format!(
            ": written {ago} s ago, at {}",
            written.format(true)
        ));
    }
    if let Some(rows) = status.rows {
        let s = if rows == 1 { "" } else { "s" };
        out.push_str(&format!(", {rows} row{s}"));
    }
    out.push('\n');
    if status.other_query {
        out.push_str("  of another query than nq.yaml says now: nq run --rebuild starts it over\n");
    }

    if let Some(error) = &status.error {
        out.push_str(&format!(
            "  error: {error}\n  what was given before it stands\n"
        ));
    }

    for source in &status.sources {
        let at = source
            .position
            .as_ref()
            .map_or("no position".to_string(), position);
        let behind = match &source.behind {
            Some(behind) => format!(", {behind} behind"),
            None => String::new(),
        };
        let aside = match source.aside.as_ref().and_then(set_aside) {
            Some(aside) => format!(", {aside}"),
            None => String::new(),
        };
        out.push_str(&format!(
            "  source {}: at {at}{behind}{aside}\n",
            source.name
        ));
        if let Some(problem) = &source.problem {
            out.push_str(&format!("    {problem}\n"));
        }
    }

    let entries: usize = status.tables.iter().map(|t| t.entries).sum();
    let bytes: usize = status.tables.iter().map(|t| t.bytes).sum();
    let on_disk = file.map_or(String::new(), |file| format!(", {} on disk", size(file)));
    out.push_str(&format!(
        "  state: {entries} entries, {}{on_disk}\n",
        size(bytes as u64)
    ));
    for table in &status.tables {
        let TableStatus {
            what,
            span,
            entries,
            bytes,
        } = table;
        let expression = match span {
            Some(span) => format!("  `{}`", text(query, Some(*span))),
            None => String::new(),
        };
        out.push_str(&format!(
            "  {entries:>9}  {:>9}  {what}{expression}\n",
            size(*bytes as u64)
        ));
    }
    out
}
