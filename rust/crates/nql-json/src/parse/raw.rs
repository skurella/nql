//! A JSON value as it is written, for a format that reads it by rules of its
//! own: a number keeps its digits, an object its keys in order.

use super::{Fail, Keys, Parser};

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
    let found = parser.raw().and_then(|found| parser.end().map(|()| found));
    found.map_err(|fail| parser.error(fail).0)
}

impl Parser<'_> {
    fn raw(&mut self) -> Result<Raw, Fail> {
        Ok(match self.peek() {
            b'"' => Raw::String(self.string()?.into_owned()),
            b'{' => {
                let mut entries = Vec::new();
                self.object(|parser, key| {
                    entries.push((key.into_owned(), parser.raw()?));
                    Ok(())
                })?;
                Raw::Object(entries)
            }
            b'[' => {
                let mut items = Vec::new();
                self.array(|parser, _| {
                    items.push(parser.raw()?);
                    Ok(())
                })?;
                Raw::Array(items)
            }
            b'-' | b'0'..=b'9' => Raw::Number(self.number()?.to_string()),
            _ => match self.value()? {
                nql::types::value::Value::Bool(b) => Raw::Bool(b),
                _ => Raw::Null,
            },
        })
    }
}
