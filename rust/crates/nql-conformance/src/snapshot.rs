//! Reads an `.ambr` file, the format syrupy writes Python's snapshots in:
//!
//! ```text
//! # serializer version: 1
//! # name: test_values[42]
//!   '''
//!   query: 42
//!   ...
//!   '''
//! # ---
//! ```

/// The text of one snapshot.
#[derive(Debug, PartialEq)]
pub struct Snapshot {
    /// The line of the file that the text starts on, counted from 1.
    pub first_line: usize,
    /// The text, without the two spaces the file indents it by.
    pub text: String,
}

/// The snapshots in `content`, the content of the file named `file`. Panics on
/// a line that does not fit the format.
///
/// The `# name:` line is not kept: it holds the query with characters escaped.
pub fn parse_snapshots(content: &str, file: &str) -> Vec<Snapshot> {
    let Some(content) = content.strip_suffix('\n') else {
        panic!("{file}: no newline at the end of the file");
    };
    // Split on `\n` only: a query may hold other line break characters.
    let mut lines = content.split('\n').zip(1..);

    let version = lines.next().map(|(line, _)| line);
    assert!(
        version == Some("# serializer version: 1"),
        "{file}:1: expected `# serializer version: 1`"
    );

    let mut snapshots = Vec::new();
    while let Some((name_line, number)) = lines.next() {
        assert!(
            name_line.starts_with("# name: "),
            "{file}:{number}: expected `# name: ...`, found {name_line:?}"
        );
        let opening = lines.next().map(|(line, _)| line);
        assert!(
            opening == Some("  '''"),
            "{file}:{}: expected `  '''`",
            number + 1
        );

        // The text runs to the closing quotes.
        let first_line = number + 2;
        let mut text_lines = Vec::new();
        loop {
            let Some((line, number)) = lines.next() else {
                panic!("{file}:{first_line}: the snapshot starting here is not closed");
            };
            if line == "  '''" {
                break;
            }
            let Some(text_line) = line.strip_prefix("  ") else {
                panic!("{file}:{number}: expected two spaces of indent, found {line:?}");
            };
            text_lines.push(text_line);
        }

        let divider = lines.next().map(|(line, _)| line);
        assert!(
            divider == Some("# ---"),
            "{file}:{first_line}: expected `# ---` after the snapshot starting here"
        );
        snapshots.push(Snapshot {
            first_line,
            text: text_lines.join("\n"),
        });
    }
    snapshots
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_snapshot_is_read_with_its_first_line_and_without_the_indent() {
        let content = "# serializer version: 1\n\
                       # name: test_x[a]\n  '''\n  query: a\n  ast:\n    a\n  '''\n# ---\n\
                       # name: test_x[b]\n  '''\n  query: b\n  '''\n# ---\n";

        let snapshots = parse_snapshots(content, "test_x.ambr");

        let first = Snapshot {
            first_line: 4,
            text: "query: a\nast:\n  a".to_string(),
        };
        let second = Snapshot {
            first_line: 11,
            text: "query: b".to_string(),
        };
        assert_eq!(snapshots, [first, second]);
    }

    #[test]
    #[should_panic(expected = "test_x.ambr:5: expected two spaces of indent")]
    fn a_line_without_the_indent_is_rejected() {
        let content = "# serializer version: 1\n\
                       # name: test_x[a]\n  '''\n  query: a\nast:\n  '''\n# ---\n";

        parse_snapshots(content, "test_x.ambr");
    }
}
