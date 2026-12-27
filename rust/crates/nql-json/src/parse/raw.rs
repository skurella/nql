//! A JSON value as it is written, for a format that reads it by rules of its
//! own: a number keeps its digits, an object its keys in order.

use super::{Fail, Keys, Parser, MAX_DEPTH};

/// A format that wraps values may be deeper than they are: a change takes two
/// levels for each of its value's.
const DEPTH: u32 = 2 * MAX_DEPTH + 16;

#[derive(Clone, Debug, PartialEq)]
pub enum Raw {
    Null,
    Bool(bool),
    /// The digits, as written.
    Number(String),
    String(String),
    Array(Vec<Raw>),
    Object(Vec<(String, Raw)>),
}

/// The one value `text` holds. An error says the line and column in `name`,
/// where the text starts on `line`.
pub fn parse(text: &str, name: &str, line: u64) -> Result<Raw, String> {
    let mut keys = Keys::default();
    let mut parser = Parser::new(text, name, line, &mut keys);
    parser.max_depth = DEPTH;
    let found = parser.raw().and_then(|found| parser.end().map(|()| found));
    found.map_err(|fail| parser.error(fail).0.into())
}

/// An array or an object whose end is not read yet.
enum Open {
    Array(Vec<Raw>),
    /// The entries so far, and the key of the value to come.
    Object(Vec<(String, Raw)>, String),
}

impl Parser<'_> {
    /// The value here. It keeps what is open itself rather than calling into
    /// itself, so that a deep one needs no more stack than a shallow one.
    fn raw(&mut self) -> Result<Raw, Fail> {
        let mut open: Vec<Open> = Vec::new();
        loop {
            // A value, or the start of one that holds others.
            let mut value = match self.peek() {
                b'[' => {
                    self.descend()?;
                    self.expect(b'[')?;
                    if !self.eat(b']') {
                        open.push(Open::Array(Vec::new()));
                        continue;
                    }
                    self.depth -= 1;
                    Raw::Array(Vec::new())
                }
                b'{' => {
                    self.descend()?;
                    self.expect(b'{')?;
                    if !self.eat(b'}') {
                        let key = self.key()?;
                        open.push(Open::Object(Vec::new(), key));
                        continue;
                    }
                    self.depth -= 1;
                    Raw::Object(Vec::new())
                }
                b'"' => Raw::String(self.string()?.into_owned()),
                b'-' | b'0'..=b'9' => Raw::Number(self.number()?.to_string()),
                _ => match self.value()? {
                    nql::types::value::Value::Bool(b) => Raw::Bool(b),
                    _ => Raw::Null,
                },
            };

            // Put into what holds it, which may end here and be put in turn.
            loop {
                let ended = match open.last_mut() {
                    None => return Ok(value),
                    Some(Open::Array(items)) => {
                        items.push(value);
                        if self.eat(b',') {
                            break;
                        }
                        self.expect(b']')?;
                        Raw::Array(std::mem::take(items))
                    }
                    Some(Open::Object(entries, key)) => {
                        entries.push((std::mem::take(key), value));
                        if self.eat(b',') {
                            *key = self.key()?;
                            break;
                        }
                        self.expect(b'}')?;
                        Raw::Object(std::mem::take(entries))
                    }
                };
                open.pop();
                self.depth -= 1;
                value = ended;
            }
        }
    }

    /// A key and the colon after it.
    fn key(&mut self) -> Result<String, Fail> {
        if self.peek() != b'"' {
            return self.unexpected("a key");
        }
        let key = self.string()?.into_owned();
        self.expect(b':')?;
        Ok(key)
    }
}
