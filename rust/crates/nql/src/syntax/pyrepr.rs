//! Python `repr` literals in a description's text, written as NQL literals:
//! the departure rule of `rust/SPIKE.md` ("Literals in AST and plan", "Scan
//! key"), shared by the conformance harness and the playground's snapshot test.

use std::sync::Arc;

use crate::types::value::{format_literal, Value};

/// Read one Python literal token (`repr` of a bool, int, float or str) at the
/// start of `text`; returns the value written in NQL syntax and the rest of
/// `text`, or `None` if it is not one the rule rewrites.
fn read_repr(text: &str) -> Option<(String, &str)> {
    let first = text.chars().next()?;
    if first == '\'' || first == '"' {
        let mut out = String::new();
        let mut chars = text.char_indices().skip(1).peekable();
        while let Some((at, c)) = chars.next() {
            if c == first {
                let rest = &text[at + 1..];
                return Some((format_literal(&Value::Text(Arc::from(out))), rest));
            }
            if c != '\\' {
                out.push(c);
                continue;
            }
            let (_, escape) = chars.next()?;
            match escape {
                '\\' => out.push('\\'),
                '\'' => out.push('\''),
                '"' => out.push('"'),
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                'x' | 'u' | 'U' => {
                    let count = match escape {
                        'x' => 2,
                        'u' => 4,
                        _ => 8,
                    };
                    let mut value = 0u32;
                    for _ in 0..count {
                        value = value * 16 + chars.next()?.1.to_digit(16)?;
                    }
                    out.push(char::from_u32(value)?);
                }
                _ => return None,
            }
        }
        return None;
    }
    let end = text.find(' ').unwrap_or(text.len());
    let (token, rest) = text.split_at(end);
    let value = match token {
        "True" => "true".to_string(),
        "False" => "false".to_string(),
        _ if token.parse::<i64>().is_ok() => token.to_string(),
        // Floats print the same in Python and Rust; a big int is the
        // departure of `big_int_rule`.
        _ => token.to_string(),
    };
    Some((value, rest))
}

/// Rewrite the Python literal after `marker` (e.g. `literal ` or `scan `) on a
/// line, if the line has the shape `<spaces>marker...` or `%N = marker...`.
pub fn rewrite_line(line: &str, marker: &str) -> String {
    let trimmed = line.trim_start_matches(' ');
    let indent = line.len() - trimmed.len();
    let after_prefix = if trimmed.starts_with(marker) {
        Some(indent + marker.len())
    } else if let Some(numbered) = trimmed.strip_prefix('%') {
        let digits = numbered.bytes().take_while(u8::is_ascii_digit).count();
        let after_digits = &numbered[digits..];
        let equals = " = ";
        (digits > 0)
            .then(|| after_digits.strip_prefix(equals))
            .flatten()
            .filter(|rest| rest.starts_with(marker))
            .map(|rest| line.len() - rest.len() + marker.len())
    } else {
        None
    };
    let Some(at) = after_prefix else {
        return line.to_string();
    };
    match read_repr(&line[at..]) {
        Some((value, rest)) => format!("{}{value}{rest}", &line[..at]),
        None => line.to_string(),
    }
}

pub fn rewrite_lines(text: &str, marker: &str) -> String {
    text.split('\n')
        .map(|line| rewrite_line(line, marker))
        .collect::<Vec<_>>()
        .join("\n")
}
