//! Names as a query writes them: a bare word, or any text in backticks, where
//! a doubled backtick is one backtick.

use std::borrow::Cow;

/// Whether a bare word writes `name` wherever a name may stand.
fn is_bare(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes
        .next()
        .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
        && !matches!(name, "true" | "false" | "and" | "or" | "not")
}

/// `name` as a query writes it.
pub fn quoted(name: &str) -> Cow<'_, str> {
    match is_bare(name) {
        true => Cow::Borrowed(name),
        false => Cow::Owned(format!("`{}`", name.replace('`', "``"))),
    }
}

/// The name an identifier token writes.
pub fn unquoted(written: &str) -> Cow<'_, str> {
    match written.strip_prefix('`').and_then(|w| w.strip_suffix('`')) {
        Some(inner) => Cow::Owned(inner.replace("``", "`")),
        None => Cow::Borrowed(written),
    }
}

/// The byte length of the backticked name `text` starts with, if it is closed
/// on its line.
pub fn quoted_len(text: &str) -> Option<usize> {
    let mut chars = text.strip_prefix('`')?.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        match c {
            '\n' => return None,
            '`' if chars.next_if(|(_, c)| *c == '`').is_none() => return Some(at + 2),
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_quoted_where_a_bare_word_would_not_do() {
        assert_eq!(quoted("a_2"), "a_2");
        for (name, written) in [
            ("order id", "`order id`"),
            ("2x", "`2x`"),
            ("foo-bar", "`foo-bar`"),
            ("+1", "`+1`"),
            ("and", "`and`"),
            ("net €", "`net €`"),
            ("a`b", "`a``b`"),
            ("`", "````"),
        ] {
            assert_eq!(quoted(name), written);
            assert_eq!(unquoted(written), name);
            assert_eq!(quoted_len(written), Some(written.len()));
        }
    }

    #[test]
    fn a_name_is_closed_on_its_line() {
        for text in ["`a", "`a``", "`a\nb`", "```"] {
            assert_eq!(quoted_len(text), None, "{text}");
        }
    }
}
