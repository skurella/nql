//! The departure rules: rewrites of Python's description text before it is
//! compared with Rust's (see "Departures from Python" in `rust/SPIKE.md`).

use std::sync::Arc;

use nql::error::{ErrorKind, NqlError};
use nql::syntax::error_format::format_error;
use nql::syntax::span::Span;
use nql::types::value::{format_literal, Value};

/// A section of a description: its name (`ast`, `parse error`, ...) and its
/// whole text, header line included.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Section {
    pub name: String,
    pub text: String,
}

const SECTION_NAMES: [&str; 11] = [
    "query",
    "ast",
    "parse error",
    "type",
    "plan",
    "annotation error",
    "unsupported",
    "result",
    "execution error",
    "panic",
    "execution panic",
];

fn header_of(line: &str) -> Option<&'static str> {
    SECTION_NAMES.iter().copied().find(|name| {
        line.strip_prefix(name)
            .is_some_and(|rest| rest.starts_with(':'))
    })
}

/// Split a description (lines already without the snapshot's indent) into
/// sections.
pub fn split_sections(text: &str) -> Vec<Section> {
    let mut sections: Vec<Section> = Vec::new();
    for line in text.split('\n') {
        match header_of(line) {
            Some(name) => sections.push(Section {
                name: name.to_string(),
                text: line.to_string(),
            }),
            None => {
                if let Some(last) = sections.last_mut() {
                    last.text.push('\n');
                    last.text.push_str(line);
                }
            }
        }
    }
    sections
}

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
fn rewrite_line(line: &str, marker: &str) -> String {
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

fn rewrite_lines(text: &str, marker: &str) -> String {
    text.split('\n')
        .map(|line| rewrite_line(line, marker))
        .collect::<Vec<_>>()
        .join("\n")
}

/// An int literal beyond 64 bits (2 corpus queries): a parse error in Rust.
/// The first such literal of the AST section, in source order, which is the
/// first in post-order (literals are leaves).
fn big_int_rule(sections: &[Section], source: &str) -> Option<Vec<Section>> {
    let ast = sections.iter().find(|s| s.name == "ast")?;
    for line in ast.text.split('\n') {
        let Some(rest) = line.trim_start().strip_prefix("literal ") else {
            continue;
        };
        let Some((token, span)) = rest.split_once(" @") else {
            continue;
        };
        let digits = token.strip_prefix('-').unwrap_or(token);
        if digits.is_empty()
            || !digits.bytes().all(|b| b.is_ascii_digit())
            || token.parse::<i64>().is_ok()
        {
            continue;
        }
        let (start, end) = span.split_once(':')?;
        let error = NqlError::new(
            ErrorKind::Parse,
            "integer literal out of range",
            Span::new(start.parse().ok()?, end.parse().ok()?),
        );
        let mut rewritten: Vec<Section> = sections
            .iter()
            .take_while(|s| s.name == "query")
            .cloned()
            .collect();
        let text = format_error(&error, source);
        rewritten.push(Section {
            name: "parse error".to_string(),
            text: format!("parse error:\n{}", crate::describe::indent(&text)),
        });
        return Some(rewritten);
    }
    None
}

/// Apply every rule to Python's sections of a query.
pub fn apply_rules(sections: Vec<Section>, source: &str) -> Vec<Section> {
    let sections = big_int_rule(&sections, source).unwrap_or(sections);
    sections
        .into_iter()
        .map(|mut section| {
            if section.name == "ast" || section.name == "plan" {
                section.text = rewrite_lines(&section.text, "literal ");
            }
            if section.name == "plan" {
                section.text = rewrite_lines(&section.text, "scan ");
            }
            section
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literal_lines_are_rewritten() {
        assert_eq!(
            rewrite_line("    literal True @0:4", "literal "),
            "    literal true @0:4"
        );
        assert_eq!(
            rewrite_line("  literal 'a @ b\\n\\x01é' @0:3", "literal "),
            "  literal \"a @ b\\n\\u0001é\" @0:3"
        );
        assert_eq!(
            rewrite_line("  %2 = literal \"it's\" : text", "literal "),
            "  %2 = literal \"it's\" : text"
        );
        assert_eq!(
            rewrite_line("%2 = literal 'a : b' : text", "literal "),
            "%2 = literal \"a : b\" : text"
        );
        assert_eq!(
            rewrite_line("  list_literal @0:9", "literal "),
            "  list_literal @0:9"
        );
        assert_eq!(
            rewrite_line("  %0 = scan 'courses' : {title: text}", "scan "),
            "  %0 = scan \"courses\" : {title: text}"
        );
    }

    #[test]
    fn big_int_becomes_a_parse_error() {
        let sections = split_sections(
            "query: 99999999999999999999 + 1\nast:\n  binary_expr + @0:26\n    literal 99999999999999999999 @0:20\n    literal 1 @23:24",
        );
        let rewritten = apply_rules(sections, "99999999999999999999 + 1");
        assert_eq!(rewritten.len(), 2);
        assert!(rewritten[1]
            .text
            .starts_with("parse error:\n  integer literal out of range"));
    }
}
