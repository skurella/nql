//! Error text with a source snippet, as `python/nql/error_format.py`.

use crate::error::NqlError;
use crate::syntax::pychar::py_rstrip;
use crate::syntax::span::Span;

const EMPTY_SPAN_NOTE: &str = " (empty span)";

/// The error message followed by the source with the error's span underlined.
pub fn format_error(error: &NqlError, source: &str) -> String {
    format!("{}\n\n{}", error, format_snippet(error.span, source))
}

/// Quote `source` with a line-number gutter and underline `span` with `^`.
/// Offsets count code points; lines split on `\n` only; a tab is shown as a
/// space.
pub fn format_snippet(span: Span, source: &str) -> String {
    format_snippets(&[span], source)
}

/// `format_snippet` underlining each of `spans`, which do not overlap.
pub fn format_snippets(spans: &[Span], source: &str) -> String {
    let source_lines: Vec<&str> = source.split('\n').collect();
    let width = source_lines.len().to_string().len();
    let gutter = " ".repeat(width);
    let mut lines: Vec<String> = Vec::new();
    let mut line_start = 0usize;
    for (index, text) in source_lines.iter().enumerate() {
        let number = index + 1;
        let length = text.chars().count();
        let line_end = line_start + length; // offset of this line's newline
        let shown = text.replace('\t', " ");
        let line = format!("{number:>width$} | {shown}");
        lines.push(py_rstrip(&line).to_string());
        let mut marks: Vec<char> = Vec::new();
        let mut empty = false;
        for span in spans {
            let (lo, hi) = if span.start == span.end {
                if !(line_start <= span.start && span.start <= line_end) {
                    continue;
                }
                empty = true;
                (span.start, span.start + 1)
            } else {
                // The newline belongs to this line.
                (span.start.max(line_start), span.end.min(line_end + 1))
            };
            if lo >= hi {
                continue;
            }
            let (from, to) = (lo - line_start, hi - line_start);
            marks.resize(marks.len().max(to), ' ');
            marks[from..to].fill('^');
        }
        if !marks.is_empty() {
            let note = if empty { EMPTY_SPAN_NOTE } else { "" };
            let marks: String = marks.into_iter().collect();
            lines.push(format!("{gutter} | {marks}{note}"));
        }
        line_start = line_end + 1;
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ErrorKind;

    #[test]
    fn single_line() {
        assert_eq!(
            format_snippet(Span::new(2, 5), "a +bcd"),
            "1 | a +bcd\n  |   ^^^"
        );
    }

    #[test]
    fn empty_span_and_multiline() {
        let s = "ab\n\tc  \nd";
        assert_eq!(
            format_snippet(Span::new(1, 4), s),
            "1 | ab\n  |  ^^\n2 |  c\n  | ^\n3 | d"
        );
        assert_eq!(
            format_snippet(Span::new(9, 9), s),
            "1 | ab\n2 |  c\n3 | d\n  |  ^ (empty span)"
        );
    }

    #[test]
    fn error_has_message_first() {
        let e = NqlError::new(ErrorKind::Parse, "boom", Span::new(0, 1));
        assert_eq!(format_error(&e, "x"), "boom\n\n1 | x\n  | ^");
    }
}
