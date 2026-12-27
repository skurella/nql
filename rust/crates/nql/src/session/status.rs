//! What a kept view's state says of it, read without keeping the view: where it
//! is, how far that is behind its sources, and what it holds.

use std::collections::BTreeMap;
use std::sync::Arc;

use super::kept::{Meta, MEMORY, VIEW};
use super::{session_error, Error, Prepared};
use crate::maintain::{saved_error, Stored, View, RESULT};
use crate::package::{set_aside_up_to, Counts, Log, Wanted};
use crate::plan::node::NodeId;
use crate::syntax::span::Span;
use crate::types::time::Timestamp;
use crate::types::value::Value;

/// One source that changes.
#[derive(Clone, Debug)]
pub struct SourceStatus {
    pub name: String,
    /// Where the view has read it to, as its log says it.
    pub position: Option<Value>,
    /// What has come since, as the log says it: `12 records`. None: the log
    /// cannot say.
    pub behind: Option<String>,
    /// What is wrong with it, where the log cannot say how far it is.
    pub problem: Option<String>,
    /// The rows set aside since the state began, of a source with facts.
    pub aside: Option<Counts>,
}

/// One table of the state.
#[derive(Clone, Debug)]
pub struct TableStatus {
    /// What it is of, as `rows of orders` or `group by keys: members`.
    pub what: String,
    /// The expression of the query that keeps it.
    pub span: Option<Span>,
    pub entries: usize,
    /// Of its keys and values as they are stored.
    pub bytes: usize,
}

#[derive(Clone, Debug)]
pub struct Status {
    /// When the state was last written.
    pub written: Option<Timestamp>,
    /// The rows of a result that is a list.
    pub rows: Option<usize>,
    pub sources: Vec<SourceStatus>,
    pub tables: Vec<TableStatus>,
    /// The state is of another query than this one.
    pub other_query: bool,
    /// An error the result holds, where it does: what was given before stands.
    pub error: Option<String>,
}

/// The types the sources had when the state of these entries was begun, by
/// their names, as written in NQL. A source whose type is inferred from what it
/// holds is read with this one from then on.
pub fn saved_types(entries: &[Stored]) -> Vec<(String, String)> {
    let meta = entries.iter().find(|(node, _, _)| node == VIEW);
    let meta = meta.and_then(|(_, _, meta)| Meta::read(meta));
    let facts = meta.map(|meta| meta.identity).unwrap_or_default();
    facts
        .into_iter()
        .filter_map(|(fact, written)| {
            let name = fact.strip_prefix("type of the source '")?;
            Some((
                name.strip_suffix('\'')?.to_string(),
                as_query_writes(&written),
            ))
        })
        .collect()
}

/// A type as `parse_type` reads it, from how it is shown: a struct's fields in
/// parentheses, not braces. A field's name in backticks stays as it is.
fn as_query_writes(shown: &str) -> String {
    let mut quoted = false;
    shown
        .chars()
        .map(|c| {
            quoted ^= c == '`';
            match c {
                '{' if !quoted => '(',
                '}' if !quoted => ')',
                other => other,
            }
        })
        .collect()
}

impl Prepared {
    /// What the entries of a state of this query say; None: there is nothing in
    /// it. The sources are asked how far they are, and nothing is written.
    pub fn status(&self, entries: Vec<Stored>) -> Result<Option<Status>, Error> {
        let damaged = || session_error("the state is of another version of nql, or is damaged");
        let Some((_, _, meta)) = entries.iter().find(|(node, _, _)| node == VIEW) else {
            return Ok(None);
        };
        let meta = Meta::read(meta).ok_or_else(damaged)?;
        let view = self.view(false)?;
        let query = meta.identity.iter().find(|(name, _)| name == "query");
        let plan = meta.identity.iter().find(|(name, _)| name == "plan");
        let renamed = query.is_some_and(|(_, query)| *query != self.query);
        let other_query = renamed && plan.is_some_and(|(_, plan)| *plan != view.plan_text());

        // Each table's entries and bytes.
        let mut sizes: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
        for (node, key, value) in &entries {
            let size = sizes.entry(node).or_default();
            size.0 += 1;
            size.1 += key.len() + value.len();
        }
        let tables = sizes
            .into_iter()
            .map(|(node, (entries, bytes))| {
                let (what, span) = self.table(&view, node);
                TableStatus {
                    what,
                    span,
                    entries,
                    bytes,
                }
            })
            .collect();

        let error = entries.iter().find(|(node, _, _)| node == "result.errors");
        let error = error.map(|(_, _, value)| saved_error(value).ok_or_else(damaged));
        let error = error.transpose()?.map(|message| message.to_string());

        Ok(Some(Status {
            written: meta.written,
            rows: meta.rows,
            sources: sources(&view, meta.positions.as_ref()),
            tables,
            other_query,
            error,
        }))
    }

    /// What the state's node `node` is, and the expression that keeps it.
    fn table(&self, view: &View, node: &str) -> (String, Option<Span>) {
        let source = |index: &str| {
            let index: usize = index.parse().ok()?;
            view.sources().nth(index).map(|s| s.name.to_string())
        };
        if let Some(log) = node.strip_prefix(MEMORY) {
            return (format!("ids seen of {log}"), None);
        }
        if let Some((number, table)) = node.split_once('.') {
            if let Ok(number) = number.parse::<u32>() {
                let explained = view.explain();
                let holds = explained.keeps.iter().find(|h| h.node == NodeId(number));
                let what = holds.map_or("node", |h| h.what);
                let span = self.as_built_spans.get(number as usize);
                return (format!("{what}: {table}"), span.copied().flatten());
            }
        }
        if node.starts_with(RESULT) {
            let what = match node.ends_with(".given") {
                true => "that there is a result",
                false => "rows of the result",
            };
            return (what.to_string(), None);
        }
        let index = node.strip_prefix('s').unwrap_or_default();
        let index = index.strip_suffix(".whole").unwrap_or(index);
        match source(index) {
            Some(name) => (format!("rows of {name}"), None),
            None if node == VIEW => ("positions and what the view is".to_string(), None),
            None => (node.to_string(), None),
        }
    }
}

/// Each source with a log, its saved position and how far that is behind.
fn sources(view: &View, positions: Option<&Value>) -> Vec<SourceStatus> {
    // The logs as following opens them: named by their first source.
    let mut logs: Vec<(String, Arc<dyn Log>, Vec<Wanted>)> = Vec::new();
    for source in view.sources() {
        let Some(feed) = source.feed else {
            continue;
        };
        let wanted = Wanted {
            table: feed.table.clone(),
            fields: None,
        };
        let same = |log: &&mut (String, Arc<dyn Log>, Vec<Wanted>)| {
            std::ptr::addr_eq(Arc::as_ptr(&log.1), Arc::as_ptr(&feed.log))
        };
        match logs.iter_mut().find(same) {
            Some((_, _, tables)) => tables.push(wanted),
            // Named apart as following names them.
            None => {
                let mut name = source.name.to_string();
                let mut number = 1;
                while logs.iter().any(|log| log.0 == name) {
                    number += 1;
                    name = format!("{}#{number}", source.name);
                }
                logs.push((name, feed.log.clone(), vec![wanted]));
            }
        }
    }
    logs.into_iter()
        .map(|(name, log, tables)| {
            let position = match positions {
                Some(Value::Object(positions)) => positions.get(&name).cloned(),
                _ => None,
            };
            let found = position.as_ref().map(|from| log.behind(&tables, from));
            let (behind, problem) = match found {
                Some(Ok(behind)) => (behind, None),
                Some(Err(error)) => (None, Some(error.0.into())),
                None => (None, None),
            };
            let aside = position.as_ref().and_then(set_aside_up_to);
            let position = position.map(|from| log.shown(&from));
            SourceStatus {
                name,
                position,
                behind,
                problem,
                aside,
            }
        })
        .collect()
}
