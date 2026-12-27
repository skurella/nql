//! `nq explain`: what each source is asked, and what is done in memory.

use nql::maintain::Gives;
use nql::package::Names;
use nql::session::{FinalRows, Grows, Prepared, Standing, Step, Waits, WaitsFor};
use nql::syntax::span::Span;
use unicode_width::UnicodeWidthStr;

use crate::layout::Paint;

/// The text of `span` in the query, on one line and cut short.
pub(crate) fn text(query: &str, span: Option<Span>) -> String {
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

/// `explain --follow`: what following gives, keeps and computes again, and
/// what it does with each source.
/// A length of time of `nanos`, as `90s` or `1h`.
fn length(nanos: i128) -> String {
    let millis = nanos / 1_000_000;
    for (unit, size) in [
        ("d", 86_400_000),
        ("h", 3_600_000),
        ("m", 60_000),
        ("s", 1_000),
    ] {
        if millis != 0 && millis % size == 0 {
            return format!("{}{unit}", millis / size);
        }
    }
    format!("{millis}ms")
}

/// An end that counts the time itself is a nanosecond past it: without that.
fn whole(nanos: i128) -> i128 {
    match nanos.rem_euclid(1_000_000_000) {
        1 => nanos - 1,
        _ => nanos,
    }
}

/// `time` moved by `nanos`, as `ts + 1h`.
fn moved(time: &str, nanos: i128) -> String {
    let nanos = whole(nanos);
    match nanos {
        0 => time.to_string(),
        1.. => format!("{time} + {}", length(nanos)),
        _ => format!("{time} - {}", length(-nanos)),
    }
}

/// When a row is final, and what is kept until then.
fn final_rows(rows: &FinalRows, query: &str) -> Vec<(&'static str, String)> {
    let waits = match rows {
        FinalRows::Arrival => return vec![("final", "each row as it comes".to_string())],
        FinalRows::Never { why, .. } => return vec![("final", format!("never: {why}"))],
        FinalRows::Waits(waits) => waits,
    };
    let Waits {
        source,
        time,
        window,
        ahead,
        session,
        matched,
    } = waits;
    if let Some(gap) = session {
        let waited = format!(
            "`{time}` of its session's last row of {source} by {}",
            length(*gap)
        );
        return vec![
            ("final", format!("when the watermarks pass {waited}")),
            ("", "its rows go when it is given".to_string()),
        ];
    }
    // A row is not given before its own time, however early what it looks at
    // ends.
    let ahead = (*ahead).max(0);
    let waited = match window {
        Some(window) => {
            let window = text(query, *window);
            match whole(ahead) {
                0 => format!("the end of its window, `{window}`"),
                ahead => format!("{} past the end of its window, `{window}`", length(ahead)),
            }
        }
        None => format!("`{}` of its row of {source}", moved(time, ahead)),
    };
    let mut lines = vec![
        ("final", format!("when the watermarks pass {waited}")),
        (
            "",
            "with --final, what is kept for a row goes when it is given".to_string(),
        ),
    ];
    // Each source once, kept as long as the match that looks back furthest.
    let mut kept: Vec<(&str, &str, Option<i128>)> = Vec::new();
    for other in matched {
        let WaitsFor {
            source,
            time: own,
            behind,
            ahead: other_ahead,
        } = other;
        let looks = format!(
            "a row of {} looks at {source} before `{}`",
            waits.source,
            moved(time, *other_ahead)
        );
        if !lines.iter().any(|(_, line)| *line == looks) {
            lines.push(("", looks));
        }
        match kept.iter_mut().find(|(name, ..)| name == source) {
            Some((.., most)) => *most = most.zip(*behind).map(|(a, b)| a.max(b)),
            None => kept.push((source, own, *behind)),
        }
    }
    for (source, own, behind) in kept {
        let line = match behind {
            Some(_) if window.is_some() => format!(
                "a row of {source} until the window of the last row that looks at it closes"
            ),
            Some(behind) => format!(
                "a row of {source} until no row that looks at it is open: {} after its {own}",
                length(whole((behind + ahead).max(0)))
            ),
            None => format!(
                "every row of {source}: nothing bounds its {own} from below, so a later row \
                 may look at it"
            ),
        };
        lines.push(("kept", line));
    }
    lines
}

pub fn follow(standing: &Standing, query: &str, asked_final: bool, paint: Paint) -> String {
    let once = asked_final && !matches!(standing.final_rows, FinalRows::Never { .. });
    let gives = match standing.gives {
        _ if once => "rows that only come, each once, when it is final",
        Gives::RowsCome => "rows that only come",
        Gives::RowsChange => "rows that come, change and go",
        Gives::Value => "one value that changes",
    };
    let mut lines: Vec<(&str, String)> = vec![("gives", gives.to_string())];

    // Final rows drop what a row needed when it is given, so that what is kept
    // goes with the rows still open, unless a source is kept whole.
    let dropped = asked_final
        && matches!(&standing.final_rows, FinalRows::Waits(waits)
            if waits.matched.iter().all(|matched| matched.behind.is_some()));

    // The worst first.
    let mut keeps: Vec<(u8, String, String)> = standing
        .keeps
        .iter()
        .map(|keeps| {
            let (rank, grows) = match &keeps.grows {
                Grows::WithInput if dropped => (0, "grows with the open rows".to_string()),
                Grows::WithInput => (0, "grows with the input".to_string()),
                Grows::WithNumberOf(of) => {
                    let of = text(query, *of);
                    let open = if dropped { "open " } else { "" };
                    (1, format!("grows with the number of {open}`{of}`"))
                }
                Grows::Bounded(None) => (2, "bounded".to_string()),
                Grows::Bounded(Some(1)) => (2, "bounded: one entry".to_string()),
                Grows::Bounded(Some(n)) => (2, format!("bounded: {n} entries")),
            };
            let mut what = keeps.what.to_string();
            if keeps.span.is_some() {
                what = format!("{what}, for {}", text(query, keeps.span));
            }
            (rank, grows, what)
        })
        .collect();
    keeps.sort();
    if keeps.is_empty() {
        lines.push(("keeps", "nothing".to_string()));
    }
    let width = keeps.iter().map(|k| k.1.width()).max().unwrap_or(0);
    for (index, (_, grows, what)) in keeps.into_iter().enumerate() {
        let pad = " ".repeat(width - grows.width());
        let verb = if index == 0 { "keeps" } else { "" };
        lines.push((verb, format!("{grows}{pad}  {what}")));
    }
    for (index, span) in standing.again.iter().enumerate() {
        let verb = if index == 0 { "computes again" } else { "" };
        lines.push((verb, text(query, Some(*span))));
    }
    // Without event time there is nothing to say of final rows, unless asked.
    if asked_final || standing.sources.iter().any(|source| source.timed) {
        lines.extend(final_rows(&standing.final_rows, query));
    }
    let mut said = Vec::new();
    for source in &standing.sources {
        let rows = match source.keeps_rows {
            true if dropped => "its rows are kept while an open row reads them",
            true => "its rows are kept",
            false => "no rows are kept",
        };
        let how = match &source.follows {
            None => format!("{}, read once", source.name),
            Some(names) => {
                let by = match names {
                    Names::Given if source.grows => "as rows are appended".to_string(),
                    Names::Given => "by the ids its log gives".to_string(),
                    Names::Fields(fields) => format!("by its key {}", fields.join(", ")),
                    Names::Whole => "by whole rows".to_string(),
                };
                format!("{} {by}; {rows}", source.name)
            }
        };
        // A source the query reads several times is one that is followed.
        if !said.contains(&how) {
            said.push(how.clone());
            lines.push(("follows", how));
        }
    }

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
