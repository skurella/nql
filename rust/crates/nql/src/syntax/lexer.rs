//! The lexer: the terminals of `grammar.lark` with Lark's `common`
//! definitions of numbers and strings. It is an iterator the parser pulls, so
//! an error is found where Lark finds it. Offsets count code points.
//!
//! A word that is a keyword in Python's grammar (`true`, `false`, `and`, `or`,
//! `not`) is an identifier where Python's contextual lexer would not read it
//! as the keyword, decided from the token stream alone (decision 3):
//! - `and` and `or` are keywords only after a token that can end an
//!   expression (an identifier, a literal, `true`, `false`, `)`, `]`, `}`, `!`);
//! - `not` is an identifier after an arithmetic, `??` or comparison operator,
//!   or after `::` or `::?`;
//! - any of the five is an identifier after `.`, or before `:` (not before
//!   `::` or `::?`).
//!
//! `?` can end an expression, as `!` can. `??`, `::` and `::?` are the longest
//! match.

use std::cell::Cell;

use crate::syntax::pychar::py_isspace;
use crate::syntax::span::Span;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tok<'a> {
    Ident(&'a str),
    Int(&'a str),
    Float(&'a str),
    /// A text literal with its quotes, as written.
    Str(&'a str),
    True,
    False,
    And,
    Or,
    Not,
    /// `=`, `!=`, `<=`, `>=`, `<` or `>`.
    Compare(&'static str),
    Arrow,
    Pipe,
    Coalesce,
    Question,
    Cast,
    CastIf,
    Plus,
    Minus,
    Star,
    Slash,
    SlashSlash,
    Percent,
    Bang,
    LParen,
    RParen,
    LBracket,
    RBracket,
    LBrace,
    RBrace,
    Comma,
    Colon,
    Dot,
}

/// A character no terminal starts with, or an unterminated text literal's
/// opening quote.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LexError {
    pub span: Span,
    pub ch: char,
}

/// What the parse driver reads back after the parser has run.
#[derive(Default)]
pub struct LexState {
    /// The end of the last token returned.
    pub last_end: Cell<usize>,
    /// Whether any token was returned.
    pub any_token: Cell<bool>,
}

pub struct Lexer<'a> {
    src: &'a str,
    byte: usize,
    cp: usize,
    prev_ends_expression: bool,
    prev_is_dot: bool,
    prev_is_operator: bool,
    failed: bool,
    state: &'a LexState,
}

pub type Item<'a> = Result<(usize, Tok<'a>, usize), LexError>;

impl<'a> Lexer<'a> {
    pub fn new(src: &'a str, state: &'a LexState) -> Lexer<'a> {
        Lexer {
            src,
            byte: 0,
            cp: 0,
            prev_ends_expression: false,
            prev_is_dot: false,
            prev_is_operator: false,
            failed: false,
            state,
        }
    }

    fn rest(&self) -> &'a str {
        &self.src[self.byte..]
    }

    /// Advance over some code points, given their byte length and count.
    fn bump(&mut self, bytes: usize, code_points: usize) {
        self.byte += bytes;
        self.cp += code_points;
    }

    /// Skip whitespace and `--` comments.
    fn skip_ignored(&mut self) {
        loop {
            let rest = self.rest();
            let mut chars = rest.chars();
            match chars.next() {
                Some(c) if py_isspace(c) => self.bump(c.len_utf8(), 1),
                Some('-') if rest.starts_with("--") => {
                    let mut bytes = 0;
                    let mut count = 0;
                    for c in rest.chars() {
                        if c == '\r' || c == '\n' {
                            break;
                        }
                        bytes += c.len_utf8();
                        count += 1;
                    }
                    self.bump(bytes, count);
                }
                _ => return,
            }
        }
    }

    /// The next character after whitespace and comments, from byte `from`.
    fn next_significant_is_colon(&self, from: usize) -> bool {
        let mut probe = Lexer {
            src: self.src,
            byte: from,
            cp: 0,
            prev_ends_expression: false,
            prev_is_dot: false,
            prev_is_operator: false,
            failed: true,
            state: self.state,
        };
        probe.skip_ignored();
        let rest = probe.rest();
        // `::` and `::?` cast, so what is before them is not a field name.
        if rest.starts_with("::") {
            return false;
        }
        rest.starts_with(':')
    }

    fn finish(&mut self, start: usize, tok: Tok<'a>) -> Item<'a> {
        self.prev_ends_expression = matches!(
            tok,
            Tok::Ident(_)
                | Tok::Int(_)
                | Tok::Float(_)
                | Tok::Str(_)
                | Tok::True
                | Tok::False
                | Tok::RParen
                | Tok::RBracket
                | Tok::RBrace
                | Tok::Bang
                | Tok::Question
        );
        self.prev_is_dot = tok == Tok::Dot;
        self.prev_is_operator = matches!(
            tok,
            Tok::Plus
                | Tok::Minus
                | Tok::Star
                | Tok::Slash
                | Tok::SlashSlash
                | Tok::Percent
                | Tok::Coalesce
                | Tok::Compare(_)
                | Tok::Cast
                | Tok::CastIf
        );
        self.state.last_end.set(self.cp);
        self.state.any_token.set(true);
        Ok((start, tok, self.cp))
    }

    fn lex_word(&mut self, start: usize) -> Item<'a> {
        let rest = self.rest();
        let len = rest
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
            .count();
        let word = &rest[..len];
        let after = self.byte + len;
        self.bump(len, len);
        let keyword = match word {
            "true" => Some(Tok::True),
            "false" => Some(Tok::False),
            "and" => Some(Tok::And),
            "or" => Some(Tok::Or),
            "not" => Some(Tok::Not),
            _ => None,
        };
        let tok = match keyword {
            Some(Tok::And | Tok::Or) if !self.prev_ends_expression => Tok::Ident(word),
            Some(Tok::Not) if self.prev_is_operator => Tok::Ident(word),
            Some(_) if self.prev_is_dot || self.next_significant_is_colon(after) => {
                Tok::Ident(word)
            }
            Some(keyword) => keyword,
            None => Tok::Ident(word),
        };
        self.finish(start, tok)
    }

    /// `INT: DIGIT+`, `DECIMAL: INT "." INT? | "." INT`,
    /// `FLOAT: INT _EXP | DECIMAL _EXP?`, `_EXP: ("e"|"E") ["+"|"-"] INT`.
    /// Returns the byte length and whether it is a float, or `None` if the
    /// text here is not a number (a `.` not followed by a digit).
    fn number_len(&self) -> Option<(usize, bool)> {
        let bytes = self.rest().as_bytes();
        let digits = |from: usize| {
            bytes[from..]
                .iter()
                .take_while(|b| b.is_ascii_digit())
                .count()
        };
        let exponent = |from: usize| -> usize {
            if !matches!(bytes.get(from), Some(b'e' | b'E')) {
                return 0;
            }
            let mut at = from + 1;
            if matches!(bytes.get(at), Some(b'+' | b'-')) {
                at += 1;
            }
            let count = digits(at);
            if count == 0 { 0 } else { at + count - from }
        };
        let int_len = digits(0);
        if int_len > 0 {
            if bytes.get(int_len) == Some(&b'.') {
                let decimal = int_len + 1 + digits(int_len + 1);
                return Some((decimal + exponent(decimal), true));
            }
            let exp = exponent(int_len);
            if exp > 0 {
                return Some((int_len + exp, true));
            }
            return Some((int_len, false));
        }
        if bytes.first() == Some(&b'.') {
            let fraction = digits(1);
            if fraction > 0 {
                let decimal = 1 + fraction;
                return Some((decimal + exponent(decimal), true));
            }
        }
        None
    }

    /// `ESCAPED_STRING`: a quote, then up to the first quote preceded by an
    /// even number of backslashes, with no newline in between. Returns the
    /// byte length and the code-point count, or `None` if unterminated.
    fn string_len(&self) -> Option<(usize, usize)> {
        let mut bytes = 1;
        let mut count = 1;
        let mut backslashes = 0usize;
        for c in self.rest()[1..].chars() {
            bytes += c.len_utf8();
            count += 1;
            match c {
                '\n' => return None,
                '"' if backslashes.is_multiple_of(2) => return Some((bytes, count)),
                '\\' => backslashes += 1,
                _ => backslashes = 0,
            }
        }
        None
    }
}

impl<'a> Iterator for Lexer<'a> {
    type Item = Item<'a>;

    fn next(&mut self) -> Option<Item<'a>> {
        let item = self.next_item();
        if matches!(item, Some(Err(_))) {
            self.failed = true;
        }
        item
    }
}

impl<'a> Lexer<'a> {
    fn next_item(&mut self) -> Option<Item<'a>> {
        if self.failed {
            return None;
        }
        self.skip_ignored();
        let rest = self.rest();
        let first = rest.chars().next()?;
        let start = self.cp;
        let start_byte = self.byte;
        if first.is_ascii_alphabetic() || first == '_' {
            return Some(self.lex_word(start));
        }
        // A `.` starts a number only before a digit.
        let number_start = first.is_ascii_digit() || first == '.';
        if number_start && let Some((len, is_float)) = self.number_len() {
            let text = &self.src[start_byte..start_byte + len];
            self.bump(len, len);
            let tok = if is_float {
                Tok::Float(text)
            } else {
                Tok::Int(text)
            };
            return Some(self.finish(start, tok));
        }
        if first == '"' {
            return Some(match self.string_len() {
                Some((len, count)) => {
                    let text = &self.src[start_byte..start_byte + len];
                    self.bump(len, count);
                    self.finish(start, Tok::Str(text))
                }
                None => Err(LexError {
                    span: Span::new(start, start + 1),
                    ch: '"',
                }),
            });
        }
        let second = rest.chars().nth(1);
        let (tok, len) = match (first, second) {
            ('=', Some('>')) => (Tok::Arrow, 2),
            ('=', _) => (Tok::Compare("="), 1),
            ('!', Some('=')) => (Tok::Compare("!="), 2),
            ('!', _) => (Tok::Bang, 1),
            ('<', Some('=')) => (Tok::Compare("<="), 2),
            ('<', _) => (Tok::Compare("<"), 1),
            ('>', Some('=')) => (Tok::Compare(">="), 2),
            ('>', _) => (Tok::Compare(">"), 1),
            ('?', Some('?')) => (Tok::Coalesce, 2),
            ('?', _) => (Tok::Question, 1),
            (':', Some(':')) => match rest.chars().nth(2) {
                Some('?') => (Tok::CastIf, 3),
                _ => (Tok::Cast, 2),
            },
            ('/', Some('/')) => (Tok::SlashSlash, 2),
            ('/', _) => (Tok::Slash, 1),
            ('|', _) => (Tok::Pipe, 1),
            ('+', _) => (Tok::Plus, 1),
            ('-', _) => (Tok::Minus, 1),
            ('*', _) => (Tok::Star, 1),
            ('%', _) => (Tok::Percent, 1),
            ('(', _) => (Tok::LParen, 1),
            (')', _) => (Tok::RParen, 1),
            ('[', _) => (Tok::LBracket, 1),
            (']', _) => (Tok::RBracket, 1),
            ('{', _) => (Tok::LBrace, 1),
            ('}', _) => (Tok::RBrace, 1),
            (',', _) => (Tok::Comma, 1),
            (':', _) => (Tok::Colon, 1),
            ('.', _) => (Tok::Dot, 1),
            (ch, _) => {
                return Some(Err(LexError {
                    span: Span::new(start, start + 1),
                    ch,
                }));
            }
        };
        self.bump(len, len);
        Some(self.finish(start, tok))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lex(src: &str) -> Vec<Tok<'_>> {
        let state: &'static LexState = Box::leak(Box::default());
        Lexer::new(src, state)
            .map(|item| item.expect("lexes").1)
            .collect()
    }

    fn lex_err(src: &str) -> LexError {
        let state = LexState::default();
        Lexer::new(src, &state)
            .find_map(Result::err)
            .expect("a lex error")
    }

    #[test]
    fn numbers() {
        assert_eq!(lex("12"), [Tok::Int("12")]);
        assert_eq!(lex("1.5"), [Tok::Float("1.5")]);
        assert_eq!(lex("1."), [Tok::Float("1.")]);
        assert_eq!(lex(".5"), [Tok::Float(".5")]);
        assert_eq!(lex("1e5"), [Tok::Float("1e5")]);
        assert_eq!(lex("1.e3"), [Tok::Float("1.e3")]);
        assert_eq!(lex("1E-3"), [Tok::Float("1E-3")]);
        assert_eq!(lex("1e"), [Tok::Int("1"), Tok::Ident("e")]);
        assert_eq!(lex("1e+"), [Tok::Int("1"), Tok::Ident("e"), Tok::Plus]);
        assert_eq!(lex("1.5e"), [Tok::Float("1.5"), Tok::Ident("e")]);
        assert_eq!(lex("1.5.3"), [Tok::Float("1.5"), Tok::Float(".3")]);
        assert_eq!(lex("x.1"), [Tok::Ident("x"), Tok::Float(".1")]);
        assert_eq!(lex("x.a"), [Tok::Ident("x"), Tok::Dot, Tok::Ident("a")]);
    }

    #[test]
    fn operators_take_the_longest() {
        assert_eq!(
            lex("x!=0"),
            [Tok::Ident("x"), Tok::Compare("!="), Tok::Int("0")]
        );
        assert_eq!(lex("x! = 0")[1..3], [Tok::Bang, Tok::Compare("=")]);
        assert_eq!(lex("a//b")[1], Tok::SlashSlash);
        assert_eq!(lex("a/ /b")[1..3], [Tok::Slash, Tok::Slash]);
        assert_eq!(lex("a=>b")[1], Tok::Arrow);
        assert_eq!(lex("a??b")[1], Tok::Coalesce);
        assert_eq!(lex("a???")[1..], [Tok::Coalesce, Tok::Question]);
        assert_eq!(lex("a? ?")[1..], [Tok::Question, Tok::Question]);
        assert_eq!(lex("a::b")[1], Tok::Cast);
        assert_eq!(lex("a::?b")[1], Tok::CastIf);
        assert_eq!(lex("a::??b")[1..3], [Tok::CastIf, Tok::Question]);
        assert_eq!(lex("a:::b")[1..3], [Tok::Cast, Tok::Colon]);
        assert_eq!(lex("a: :b")[1..3], [Tok::Colon, Tok::Colon]);
        assert_eq!(
            lex("<= >= < > ="),
            [
                Tok::Compare("<="),
                Tok::Compare(">="),
                Tok::Compare("<"),
                Tok::Compare(">"),
                Tok::Compare("=")
            ]
        );
    }

    #[test]
    fn comments_and_whitespace() {
        assert_eq!(lex("1--1"), [Tok::Int("1")]);
        assert_eq!(
            lex("1 -- c\n+ 2"),
            [Tok::Int("1"), Tok::Plus, Tok::Int("2")]
        );
        assert_eq!(
            lex("1 -- c\r+ 2"),
            [Tok::Int("1"), Tok::Plus, Tok::Int("2")]
        );
        assert_eq!(lex("1 - -1")[1], Tok::Minus);
        // Python's whitespace: U+001C, U+0085, U+00A0, U+3000.
        assert_eq!(
            lex("1\u{1c}+\u{85}2\u{a0}\u{3000}"),
            [Tok::Int("1"), Tok::Plus, Tok::Int("2")]
        );
        assert_eq!(lex_err("1 \u{200b} 2").ch, '\u{200b}');
    }

    #[test]
    fn strings() {
        assert_eq!(lex(r#""a""#), [Tok::Str(r#""a""#)]);
        assert_eq!(lex(r#""a\"b""#), [Tok::Str(r#""a\"b""#)]);
        assert_eq!(lex(r#""a\\" b"#), [Tok::Str(r#""a\\""#), Tok::Ident("b")]);
        assert_eq!(lex(r#""\\\"x""#), [Tok::Str(r#""\\\"x""#)]);
        // An odd run of backslashes does not close the literal.
        assert_eq!(lex_err("\"a\\\"").span, Span::new(0, 1));
        assert_eq!(lex_err("x \"a\nb\"").span, Span::new(2, 3));
        assert_eq!(lex_err("\"abc").ch, '"');
        // Positions count code points.
        assert_eq!(lex_err("\"é\" \"x").span, Span::new(4, 5));
    }

    #[test]
    fn unexpected_characters() {
        assert_eq!(lex_err("1 $").span, Span::new(2, 3));
        assert_eq!(lex_err("@").ch, '@');
        assert_eq!(lex_err("x & y").span, Span::new(2, 3));
        assert_eq!(lex_err("'a'").ch, '\'');
    }

    #[test]
    fn keywords_decision_3() {
        use Tok::*;
        // `and`/`or` after something that ends an expression are keywords.
        assert_eq!(lex("x and y"), [Ident("x"), And, Ident("y")]);
        assert_eq!(lex("(x) or y")[2..4], [RParen, Or]);
        assert_eq!(lex("x! and y")[2], And);
        assert_eq!(lex("true and false"), [True, And, False]);
        // Elsewhere they are identifiers.
        assert_eq!(lex("and"), [Ident("and")]);
        assert_eq!(lex("[and, or]")[1], Ident("and"));
        assert_eq!(lex("x and and"), [Ident("x"), And, Ident("and")]);
        assert_eq!(lex("or(1)")[0], Ident("or"));
        assert_eq!(lex("{and}")[1], Ident("and"));
        assert_eq!(lex("x | and => and")[2], Ident("and"));
        // `not`, `true`, `false` stay keywords except after `.` or before `:`.
        assert_eq!(lex("not x")[0], Not);
        for op in [
            "+", "-", "*", "/", "//", "%", "??", "=", "!=", "<", "<=", ">", ">=",
        ] {
            assert_eq!(lex(&format!("x {op} not"))[2], Ident("not"), "{op}");
        }
        assert_eq!(lex("x < not and y")[2..4], [Ident("not"), And]);
        assert_eq!(lex("{x: 1}.not")[6], Ident("not"));
        assert_eq!(lex("x.true")[2], Ident("true"));
        assert_eq!(lex("{not: 1}")[1], Ident("not"));
        assert_eq!(lex("f(true : 1)")[2], Ident("true"));
        assert_eq!(lex("{or -- c\n : 1}")[1], Ident("or"));
        assert_eq!(lex("x or\n:")[1], Ident("or"));
        // `::` and `::?` are not `:`.
        assert_eq!(lex("{true::int}")[1], True);
        assert_eq!(lex("{not ::?int}")[1], Not);
        assert_eq!(lex("x::not")[2], Ident("not"));
        assert_eq!(lex("x::?not")[2], Ident("not"));
        assert_eq!(lex("x::and")[2], Ident("and"));
        // `?` ends an expression.
        assert_eq!(lex("x? and y")[2], And);
        assert_eq!(lex("x? or y")[2], Or);
        // A longer word is an identifier.
        assert_eq!(lex("1 andy"), [Int("1"), Ident("andy")]);
        assert_eq!(lex("nothing")[0], Ident("nothing"));
    }

    #[test]
    fn spans_count_code_points() {
        let state = LexState::default();
        let spans: Vec<_> = Lexer::new("x + \"é\" y", &state)
            .map(|item| item.unwrap())
            .map(|(l, _, r)| (l, r))
            .collect();
        assert_eq!(spans, [(0, 1), (2, 3), (4, 7), (8, 9)]);
        // An error ends the token stream.
        let state = LexState::default();
        let items: Vec<_> = Lexer::new("é + 1", &state).collect();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].unwrap_err().span, Span::new(0, 1));
    }
}
