//! The departure rules: rewrites of Python's description text before it is
//! compared with Rust's (see "Departures from Python" in `rust/SPIKE.md`).

use nql::error::{ErrorKind, NqlError};
use nql::syntax::error_format::format_error;
use nql::syntax::pyrepr::rewrite_lines;
use nql::syntax::span::Span;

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
    use nql::syntax::pyrepr::rewrite_line;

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
