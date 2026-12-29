//! Python's `repr` literals in a text description, as NQL writes them.
//!
//! Rust writes a literal and a scan's key as NQL does (`literal true`,
//! `literal "a"`, `scan "courses"`); Python writes their `repr` (`literal True`,
//! `literal 'a'`, `scan 'courses'`). Numbers, and a type literal such as
//! `literal int?` or `literal list(int)`, are written alike by both. The
//! conformance harness and the playground's snapshot test apply this rule to
//! Python's text before comparing it with Rust's.

use std::sync::Arc;

use crate::syntax::literal_text::format_literal;
use crate::types::value::Scalar;

/// `text`, the `ast:` or `plan:` section of a description, with each literal and
/// scan key written as NQL writes it.
pub fn rewrite_reprs(text: &str) -> String {
    let lines: Vec<String> = text.split('\n').map(rewrite_line).collect();
    lines.join("\n")
}

/// `line` with the `repr` after `literal ` or `scan ` rewritten, if it is an AST
/// line (`literal ...`) or a plan line (`%N = literal ...`, `%N = scan ...`).
fn rewrite_line(line: &str) -> String {
    let Some(value) = value_of(line) else {
        return line.to_string();
    };
    let before = &line[..line.len() - value.len()];
    match read_repr(value) {
        Some((written, rest)) => format!("{before}{written}{rest}"),
        None => line.to_string(),
    }
}

/// The rest of `line` after the word the rule looks for.
fn value_of(line: &str) -> Option<&str> {
    let node = line.trim_start_matches(' ');
    let Some(numbered) = node.strip_prefix('%') else {
        return node.strip_prefix("literal ");
    };
    let after = numbered.trim_start_matches(|c: char| c.is_ascii_digit());
    let node = after.strip_prefix(" = ")?;
    node.strip_prefix("literal ")
        .or_else(|| node.strip_prefix("scan "))
}

/// Reads the `repr` of a bool or a str at the start of `text`: the value as NQL
/// writes it, and the rest of `text`. `None` for anything else.
fn read_repr(text: &str) -> Option<(String, &str)> {
    for (python, nql) in [("True", true), ("False", false)] {
        if let Some(rest) = text.strip_prefix(python) {
            return Some((format_literal(&Scalar::Bool(nql)), rest));
        }
    }
    let mut chars = text.char_indices();
    let (_, quote) = chars.next()?;
    if !matches!(quote, '\'' | '"') {
        return None;
    }
    let mut value = String::new();
    while let Some((at, c)) = chars.next() {
        if c == quote {
            let written = format_literal(&Scalar::Text(Arc::from(value)));
            return Some((written, &text[at + 1..]));
        }
        if c != '\\' {
            value.push(c);
            continue;
        }
        let (_, escape) = chars.next()?;
        let digits = match escape {
            '\\' | '\'' | '"' => {
                value.push(escape);
                continue;
            }
            'n' => {
                value.push('\n');
                continue;
            }
            'r' => {
                value.push('\r');
                continue;
            }
            't' => {
                value.push('\t');
                continue;
            }
            'x' => 2,
            'u' => 4,
            'U' => 8,
            _ => return None,
        };
        let mut code = 0u32;
        for _ in 0..digits {
            code = code * 16 + chars.next()?.1.to_digit(16)?;
        }
        value.push(char::from_u32(code)?);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_repr_is_rewritten() {
        let cases = [
            ("    literal True @0:4", "    literal true @0:4"),
            (
                "  literal 'a @ b\\n\\x01é' @0:3",
                "  literal \"a @ b\\n\\u0001é\" @0:3",
            ),
            (
                "%2 = literal \"it's\" : text",
                "%2 = literal \"it's\" : text",
            ),
            (
                "%2 = literal 'a : b' : text",
                "%2 = literal \"a : b\" : text",
            ),
            ("%12 = literal False : bool", "%12 = literal false : bool"),
            (
                "%0 = scan 'courses' : {title: text}",
                "%0 = scan \"courses\" : {title: text}",
            ),
        ];
        for (python, rust) in cases {
            assert_eq!(rewrite_line(python), rust);
        }
    }

    #[test]
    fn other_lines_are_unchanged() {
        let lines = [
            "%0 = literal int : type",
            "%0 = literal int? : type",
            "%0 = literal list(int) : type",
            "  literal 1.5 @0:3",
            "  list_literal @0:9",
            "%1 = field_access %0 'a' : int",
            "  name_ref \"literal True\" @0:3",
        ];
        for line in lines {
            assert_eq!(rewrite_line(line), line);
        }
    }
}
