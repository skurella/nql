//! `nq explain`: what each source is asked, and what is done in memory.

use nql::session::{Prepared, Step};
use nql::syntax::span::Span;
use unicode_width::UnicodeWidthStr;

use crate::layout::Paint;

/// The text of `span` in the query, on one line and cut short.
fn text(query: &str, span: Option<Span>) -> String {
    let Some(span) = span else {
        return String::new();
    };
    let written: String = query
        .chars()
        .skip(span.start)
        .take(span.end - span.start)
        .collect();
    let line = written.split_whitespace().collect::<Vec<_>>().join(" ");
    match line.chars().count() > 80 {
        true => line.chars().take(79).collect::<String>() + "…",
        false => line,
    }
}

pub fn explain(prepared: &Prepared, query: &str, paint: Paint) -> String {
    let steps = prepared.steps();
    // A database or a value in memory is no read where its tables are.
    let reads = steps
        .iter()
        .filter(|s| matches!(s, Step::Read { .. }))
        .count();
    let holds_only = |does: &str| does == "the database" || does == "a value in memory";
    let lines: Vec<(&str, String)> = steps
        .iter()
        .filter_map(|step| match step {
            Step::Read { does, .. } if reads > 1 && holds_only(does) => None,
            Step::Read { name, of, does } => {
                let what = match of {
                    // A database's own tables need no saying of what.
                    Some(of) if !does.starts_with("SELECT") || does.contains("nq_key") => {
                        format!("{name} of {of}")
                    }
                    _ => name.clone(),
                };
                Some(("read", format!("{what}: {does}")))
            }
            Step::Memory { verb, span } => Some((*verb, text(query, *span))),
            Step::Match { of, on } => {
                let on: Vec<String> = on.iter().map(|span| text(query, *span)).collect();
                Some(("match", format!("{of} by {}", on.join(" and "))))
            }
        })
        .collect();
    let width = lines.iter().map(|l| l.0.width()).max().unwrap_or(0);
    let mut out = String::new();
    for (verb, rest) in lines {
        let pad = " ".repeat(width - verb.width());
        let line = format!("{}{pad}  {rest}", paint.bold(verb));
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out
}
