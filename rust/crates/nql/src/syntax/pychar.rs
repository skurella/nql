//! Python's character predicates and `repr` of a str.

use unicode_general_category::{get_general_category, GeneralCategory};

/// Python's `str.isspace` for one character.
pub fn py_isspace(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n'
            | '\x0b'
            | '\x0c'
            | '\r'
            | '\x1c'..='\x1f'
            | ' '
            | '\u{85}'
            | '\u{a0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200a}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202f}'
            | '\u{205f}'
            | '\u{3000}'
    )
}

/// Python's `str.rstrip()` with no argument.
pub fn py_rstrip(s: &str) -> &str {
    s.trim_end_matches(py_isspace)
}

/// Python's `str.isprintable` for one character, from the Unicode general
/// category (Cc, Cf, Cs, Co, Cn, Zl, Zp, Zs other than space are not
/// printable). The crate's Unicode version may differ from Python's, so a
/// recently assigned character can differ.
pub fn py_isprintable(c: char) -> bool {
    if c == ' ' {
        return true;
    }
    !matches!(
        get_general_category(c),
        GeneralCategory::Control
            | GeneralCategory::Format
            | GeneralCategory::Surrogate
            | GeneralCategory::PrivateUse
            | GeneralCategory::Unassigned
            | GeneralCategory::LineSeparator
            | GeneralCategory::ParagraphSeparator
            | GeneralCategory::SpaceSeparator
    )
}

/// Python's `repr` of a str.
pub fn py_repr_str(s: &str) -> String {
    let quote = if s.contains('\'') && !s.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::with_capacity(s.len() + 2);
    out.push(quote);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            ' '..='~' => out.push(c),
            c if c.is_ascii() => out.push_str(&format!("\\x{:02x}", c as u32)),
            c if py_isprintable(c) => out.push(c),
            c => {
                let n = c as u32;
                if n <= 0xff {
                    out.push_str(&format!("\\x{n:02x}"));
                } else if n <= 0xffff {
                    out.push_str(&format!("\\u{n:04x}"));
                } else {
                    out.push_str(&format!("\\U{n:08x}"));
                }
            }
        }
    }
    out.push(quote);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    // Expected strings come from python3 `repr`.
    #[test]
    fn repr_matches_python() {
        let cases: &[(&str, &str)] = &[
            ("abc", "'abc'"),
            ("it's", "\"it's\""),
            ("say \"hi\"", "'say \"hi\"'"),
            ("a'b\"c", "'a\\'b\"c'"),
            ("a\\b\n\r\t", "'a\\\\b\\n\\r\\t'"),
            ("\x00\x1f\x7f", "'\\x00\\x1f\\x7f'"),
            ("é☃", "'é☃'"),
            ("\u{a0}\u{85}\u{2028}\u{200b}", "'\\xa0\\x85\\u2028\\u200b'"),
            ("😀\u{e000}\u{10ffff}", "'😀\\ue000\\U0010ffff'"),
        ];
        for (input, expected) in cases {
            assert_eq!(py_repr_str(input), *expected, "{input:?}");
        }
    }

    #[test]
    fn isspace_and_rstrip() {
        assert!(py_isspace('\x1c') && py_isspace('\u{3000}') && py_isspace('\u{85}'));
        assert!(!py_isspace('\u{200b}') && !py_isspace('a'));
        assert_eq!(py_rstrip("ab \u{a0}\x0b\n"), "ab");
    }
}
