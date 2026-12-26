//! A result as a table: nested values compactly, numbers to the right, wide
//! columns cut to fit a terminal.

use std::io::{self, Write};

use nql::package::prelude::*;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::layout::{tree, Atom, Node, Paint};

/// The narrowest a column is cut to.
const NARROWEST: usize = 8;

/// `text` with its control characters written out, so that data cannot drive a
/// terminal. New lines and tabs stay.
pub fn visible(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '\n' | '\t' => c.to_string(),
            c if c.is_control() => format!("\\x{:02x}", u32::from(c)),
            c => c.to_string(),
        })
        .collect()
}

/// A JSON string's text, on one line.
fn unquoted(json: &str) -> String {
    let text = serde_json::from_str::<String>(json).unwrap_or_else(|_| json.to_string());
    text.trim_end()
        .replace('\n', "⏎")
        .replace(['\r', '\t'], " ")
}

/// A nested value as short as it reads: no quotes.
fn compact(node: &Node, out: &mut String) {
    match node {
        Node::Atom(text, Atom::Text) => out.push_str(&unquoted(text)),
        Node::Atom(text, _) => out.push_str(text),
        Node::List(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                compact(item, out);
            }
            out.push(']');
        }
        Node::Object(fields) => {
            out.push('{');
            for (i, (key, item)) in fields.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                out.push_str(key);
                out.push_str(": ");
                compact(item, out);
            }
            out.push('}');
        }
    }
}

struct Cell {
    text: String,
    number: bool,
    null: bool,
}

fn cell(node: &Node) -> Cell {
    let mut text = String::new();
    let null = matches!(node, Node::Atom(_, Atom::Null));
    if !null {
        compact(node, &mut text);
    }
    Cell {
        text: if null { "-".to_string() } else { text },
        number: matches!(node, Node::Atom(_, Atom::Number)),
        null,
    }
}

/// `text` in at most `width` columns.
fn cut(text: &str, width: usize) -> String {
    if text.width() <= width {
        return text.to_string();
    }
    let mut out = String::new();
    let mut used = 0;
    for c in text.chars() {
        used += c.width().unwrap_or(0);
        if used >= width {
            break;
        }
        out.push(c);
    }
    out.push('…');
    out
}

/// Narrows the widest columns until the row fits `limit`.
fn fit(widths: &mut [usize], limit: usize) {
    let gaps = widths.len().saturating_sub(1) * 2;
    while widths.iter().sum::<usize>() + gaps > limit {
        let Some(widest) = widths.iter_mut().max() else {
            return;
        };
        if *widest <= NARROWEST {
            return;
        }
        *widest -= 1;
    }
}

/// Writes `rows` of `ty`; one that is not of a list is shown down, a field to
/// a line.
pub fn write(
    out: &mut dyn Write,
    ty: &NqlType,
    rows: &[Value],
    is_list: bool,
    paint: Paint,
    limit: Option<usize>,
    terminal: bool,
) -> io::Result<()> {
    let names: Vec<String> = match ty.kind.as_struct() {
        Some(record) => record.fields.iter().map(|f| f.name.clone()).collect(),
        None => vec!["value".to_string()],
    };
    let mut cells: Vec<Vec<Cell>> = rows
        .iter()
        .map(|row| match (tree(ty, row), ty.kind.as_struct()) {
            (Node::Object(fields), Some(_)) => fields.iter().map(|(_, v)| cell(v)).collect(),
            // A null struct is a row of nulls.
            (node, _) => std::iter::repeat_with(|| cell(&node))
                .take(names.len())
                .collect(),
        })
        .collect();
    let mut header: Vec<String> = names;
    if terminal {
        header = header.iter().map(|h| visible(h)).collect();
        for cell in cells.iter_mut().flatten() {
            cell.text = visible(&cell.text);
        }
    }
    // One struct reads better down than across.
    if !is_list && ty.kind.as_struct().is_some() {
        let row = cells.pop().unwrap_or_default();
        cells = header
            .into_iter()
            .zip(row)
            .map(|(name, value)| {
                let name = Cell {
                    text: name,
                    number: false,
                    null: false,
                };
                vec![name, value]
            })
            .collect();
        header = vec!["field".to_string(), "value".to_string()];
    }
    if header.is_empty() {
        return writeln!(out, "({} rows with no fields)", rows.len());
    }
    let right: Vec<bool> = (0..header.len())
        .map(|i| {
            let mut present = cells.iter().filter_map(|r| r.get(i)).filter(|c| !c.null);
            present.clone().next().is_some() && present.all(|c| c.number)
        })
        .collect();
    let mut widths: Vec<usize> = (0..header.len())
        .map(|i| {
            let widest = cells.iter().map(|row| row[i].text.width()).max();
            widest.unwrap_or(0).max(header[i].width())
        })
        .collect();
    if let Some(limit) = limit {
        fit(&mut widths, limit);
    }
    let line = |out: &mut dyn Write, texts: Vec<(String, bool)>| -> io::Result<()> {
        let mut text = String::new();
        let last = texts.len() - 1;
        for (i, (cell_text, dim)) in texts.into_iter().enumerate() {
            let shown = cut(&cell_text, widths[i]);
            let pad = " ".repeat(widths[i].saturating_sub(shown.width()));
            let shown = if dim { paint.dim(&shown) } else { shown };
            if right[i] {
                text.push_str(&pad);
                text.push_str(&shown);
            } else {
                text.push_str(&shown);
                if i < last {
                    text.push_str(&pad);
                }
            }
            if i < last {
                text.push_str("  ");
            }
        }
        writeln!(out, "{text}")
    };
    // Bold is applied to a whole header line, so that padding counts plain text.
    let mut heading = Vec::new();
    line(
        &mut heading,
        header.iter().map(|h| (h.clone(), false)).collect(),
    )?;
    let heading = String::from_utf8_lossy(&heading);
    writeln!(out, "{}", paint.bold(heading.trim_end()))?;
    let rule = widths.iter().map(|w| ("─".repeat(*w), true)).collect();
    line(out, rule)?;
    for row in &cells {
        line(out, row.iter().map(|c| (c.text.clone(), c.null)).collect())?;
    }
    Ok(())
}
