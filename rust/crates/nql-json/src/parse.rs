//! A JSON parser that builds `Value`s: of a `dynamic` value, or of a type.

use std::borrow::Cow;
use std::collections::HashSet;
use std::fmt::Write;
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::Arc;

use nql::package::PackageError;
use nql::types::decimal::Decimal;
use nql::types::domain::{convert, natural_domain, Domain};
use nql::types::element::Kind;
use nql::types::element::PrimitiveType;
use nql::types::syntax::type_syntax;
use nql::types::ty::NqlType;
use nql::types::value::{Object, Value};

pub mod raw;

/// Deeper than this is refused: parsing, and every walk of a value, recurses.
pub(crate) const MAX_DEPTH: u32 = 512;

/// Object keys seen before, to share their text between rows.
#[derive(Default)]
pub(crate) struct Keys(HashSet<Arc<str>, BuildHasherDefault<Fnv>>);

/// FNV-1a: short keys, looked up for every field of every row, and a set that
/// stops growing, so that chosen collisions cost little.
struct Fnv(u64);

impl Default for Fnv {
    fn default() -> Fnv {
        Fnv(0xcbf2_9ce4_8422_2325)
    }
}

impl Hasher for Fnv {
    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.0 = (self.0 ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3);
        }
    }

    fn finish(&self) -> u64 {
        self.0
    }
}

impl Keys {
    fn share(&mut self, key: &str) -> Arc<str> {
        if let Some(shared) = self.0.get(key) {
            return shared.clone();
        }
        let shared: Arc<str> = Arc::from(key);
        // A document used as a map has keys that never come again.
        if self.0.len() < 4096 {
            self.0.insert(shared.clone());
        }
        shared
    }
}

/// Where the text stops being JSON.
#[derive(Debug)]
pub(crate) struct Fail {
    pos: usize,
    message: String,
}

/// How a value is read as a type.
#[derive(Clone, Copy)]
pub(crate) struct Fit {
    /// Only what needs no conversion fits: an inferred type.
    pub strict: bool,
}

enum Step<'t> {
    Field(&'t str),
    Index(usize),
}

pub(crate) struct Parser<'a> {
    text: &'a str,
    bytes: &'a [u8],
    pos: usize,
    depth: u32,
    /// The deepest it may go.
    max_depth: u32,
    name: &'a str,
    /// A position and its line, from which other lines are counted.
    mark: (usize, u64),
    /// The characters of the first line that are before the text.
    indent: u64,
    keys: &'a mut Keys,
}

impl<'a> Parser<'a> {
    /// A parser of `text`, whose first line is `line` of `name`.
    pub fn new(text: &'a str, name: &'a str, line: u64, keys: &'a mut Keys) -> Parser<'a> {
        Parser {
            text,
            bytes: text.as_bytes(),
            pos: 0,
            depth: 0,
            max_depth: MAX_DEPTH,
            name,
            mark: (0, line),
            indent: 0,
            keys,
        }
    }

    /// The text starts `characters` into its first line.
    pub fn indent(&mut self, characters: u64) {
        self.indent = characters;
    }

    /// Goes on at `pos`, which is on `line`.
    pub fn resume(&mut self, pos: usize, line: u64) {
        self.pos = pos;
        if pos > 0 {
            self.mark = (pos, line);
        }
    }

    pub fn position(&self) -> usize {
        self.pos
    }

    /// The line of `pos`, which is at or after the last one asked about.
    pub fn line_at(&mut self, pos: usize) -> u64 {
        let pos = pos.min(self.bytes.len()).max(self.mark.0);
        let new_lines = self.bytes[self.mark.0..pos].iter().filter(|b| **b == b'\n');
        self.mark = (pos, self.mark.1 + new_lines.count() as u64);
        self.mark.1
    }

    pub fn error(&mut self, fail: Fail) -> PackageError {
        let pos = fail.pos.min(self.bytes.len());
        let before = &self.bytes[..pos];
        let new_line = before.iter().rposition(|b| *b == b'\n');
        let start = new_line.map_or(0, |i| i + 1);
        let mut column = self.text[start..pos].chars().count() as u64 + 1;
        if new_line.is_none() {
            column += self.indent;
        }
        // The line may be before the mark.
        let line = if pos >= self.mark.0 {
            self.line_at(pos)
        } else {
            let back = self.bytes[pos..self.mark.0].iter();
            self.mark.1 - back.filter(|b| **b == b'\n').count() as u64
        };
        PackageError::new(format!("{}:{line}:{column}: {}", self.name, fail.message))
    }

    fn fail<T>(&self, message: impl Into<String>) -> Result<T, Fail> {
        Err(Fail {
            pos: self.pos,
            message: message.into(),
        })
    }

    fn unexpected<T>(&self, wanted: &str) -> Result<T, Fail> {
        match self.text[self.pos..].chars().next() {
            Some(found) => self.fail(format!("expected {wanted}, found {found:?}")),
            None => self.fail(format!("expected {wanted}, found the end")),
        }
    }

    /// The next byte after white space, or 0 at the end.
    fn peek(&mut self) -> u8 {
        while let Some(&byte) = self.bytes.get(self.pos) {
            if !matches!(byte, b' ' | b'\n' | b'\r' | b'\t') {
                return byte;
            }
            self.pos += 1;
        }
        0
    }

    pub fn eat(&mut self, byte: u8) -> bool {
        let found = self.peek() == byte;
        self.pos += usize::from(found);
        found
    }

    pub fn expect(&mut self, byte: u8) -> Result<(), Fail> {
        if self.eat(byte) {
            return Ok(());
        }
        self.unexpected(&format!("'{}'", byte as char))
    }

    /// Nothing but white space is left.
    pub fn end(&mut self) -> Result<(), Fail> {
        self.peek();
        if self.pos == self.bytes.len() {
            return Ok(());
        }
        self.unexpected("the end")
    }

    fn descend(&mut self) -> Result<(), Fail> {
        self.depth += 1;
        if self.depth > self.max_depth {
            return self.fail(format!("nested deeper than {} levels", self.max_depth));
        }
        Ok(())
    }

    /// Runs `item` on each element of the array that starts here.
    fn array(
        &mut self,
        mut item: impl FnMut(&mut Self, usize) -> Result<(), Fail>,
    ) -> Result<(), Fail> {
        self.descend()?;
        self.expect(b'[')?;
        if !self.eat(b']') {
            for index in 0.. {
                item(self, index)?;
                if !self.eat(b',') {
                    self.expect(b']')?;
                    break;
                }
            }
        }
        self.depth -= 1;
        Ok(())
    }

    /// Runs `entry` on each key of the object that starts here; it takes the
    /// value.
    fn object(
        &mut self,
        mut entry: impl FnMut(&mut Self, Cow<'a, str>) -> Result<(), Fail>,
    ) -> Result<(), Fail> {
        self.descend()?;
        self.expect(b'{')?;
        if !self.eat(b'}') {
            loop {
                if self.peek() != b'"' {
                    return self.unexpected("a key");
                }
                let key = self.string()?;
                self.expect(b':')?;
                entry(self, key)?;
                if !self.eat(b',') {
                    self.expect(b'}')?;
                    break;
                }
            }
        }
        self.depth -= 1;
        Ok(())
    }

    /// A value that describes itself.
    pub fn value(&mut self) -> Result<Value, Fail> {
        Ok(match self.peek() {
            b'"' => Value::Text(Arc::from(&*self.string()?)),
            b'{' => {
                let mut pairs = Vec::new();
                self.object(|parser, key| {
                    let key = parser.keys.share(&key);
                    pairs.push((key, parser.value()?));
                    Ok(())
                })?;
                Value::Object(Arc::new(Object::from_pairs(pairs)))
            }
            b'[' => {
                let mut items = Vec::new();
                self.array(|parser, _| {
                    items.push(parser.value()?);
                    Ok(())
                })?;
                Value::List(items)
            }
            b'-' | b'0'..=b'9' => number_value(self.number()?),
            b't' => self.word("true", Value::Bool(true))?,
            b'f' => self.word("false", Value::Bool(false))?,
            b'n' => self.word("null", Value::Null)?,
            _ => return self.unexpected("a value"),
        })
    }

    /// Checks a value and leaves it.
    fn skip(&mut self) -> Result<(), Fail> {
        match self.peek() {
            b'"' => self.string().map(drop),
            b'{' => self.object(|parser, _| parser.skip()),
            b'[' => self.array(|parser, _| parser.skip()),
            _ => self.value().map(drop),
        }
    }

    fn word(&mut self, word: &str, value: Value) -> Result<Value, Fail> {
        if !self.bytes[self.pos..].starts_with(word.as_bytes()) {
            return self.unexpected("a value");
        }
        self.pos += word.len();
        Ok(value)
    }

    fn digits(&mut self) -> usize {
        let start = self.pos;
        while matches!(self.bytes.get(self.pos), Some(b'0'..=b'9')) {
            self.pos += 1;
        }
        self.pos - start
    }

    /// A number's text.
    fn number(&mut self) -> Result<&'a str, Fail> {
        let start = self.pos;
        let text = self.text;
        self.pos += usize::from(self.bytes.get(self.pos) == Some(&b'-'));
        let leading_zero = self.bytes.get(self.pos) == Some(&b'0');
        let whole = self.digits();
        if whole == 0 || (leading_zero && whole > 1) {
            return self.fail("not a number");
        }
        if self.bytes.get(self.pos) == Some(&b'.') {
            self.pos += 1;
            if self.digits() == 0 {
                return self.fail("not a number");
            }
        }
        if matches!(self.bytes.get(self.pos), Some(b'e' | b'E')) {
            self.pos += 1;
            self.pos += usize::from(matches!(self.bytes.get(self.pos), Some(b'+' | b'-')));
            if self.digits() == 0 {
                return self.fail("not a number");
            }
        }
        Ok(&text[start..self.pos])
    }

    /// The string that starts here, borrowed where it has no escapes.
    fn string(&mut self) -> Result<Cow<'a, str>, Fail> {
        let text = self.text;
        self.pos += 1;
        let mut start = self.pos;
        let mut unescaped = String::new();
        loop {
            let rest = &self.bytes[self.pos..];
            let Some(plain) = rest
                .iter()
                .position(|&b| b == b'"' || b == b'\\' || b < 0x20)
            else {
                self.pos = self.bytes.len();
                return self.fail("a string with no end");
            };
            self.pos += plain;
            match self.bytes[self.pos] {
                b'"' => {
                    let tail = &text[start..self.pos];
                    self.pos += 1;
                    return Ok(if unescaped.is_empty() {
                        Cow::Borrowed(tail)
                    } else {
                        unescaped.push_str(tail);
                        Cow::Owned(unescaped)
                    });
                }
                b'\\' => {
                    unescaped.push_str(&text[start..self.pos]);
                    self.pos += 1;
                    unescaped.push(self.escape()?);
                    start = self.pos;
                }
                _ => return self.fail("a control character in a string"),
            }
        }
    }

    fn escape(&mut self) -> Result<char, Fail> {
        let Some(&letter) = self.bytes.get(self.pos) else {
            return self.fail("a string with no end");
        };
        self.pos += 1;
        Ok(match letter {
            b'"' => '"',
            b'\\' => '\\',
            b'/' => '/',
            b'b' => '\u{8}',
            b'f' => '\u{c}',
            b'n' => '\n',
            b'r' => '\r',
            b't' => '\t',
            b'u' => {
                let mut code = self.hex()?;
                // Half of a surrogate pair takes the other half.
                if (0xd800..0xdc00).contains(&code) && self.bytes[self.pos..].starts_with(b"\\u") {
                    let back = self.pos;
                    self.pos += 2;
                    let low = self.hex()?;
                    if (0xdc00..0xe000).contains(&low) {
                        code = 0x10000 + ((code - 0xd800) << 10) + (low - 0xdc00);
                    } else {
                        self.pos = back;
                    }
                }
                // A lone surrogate is no character.
                char::from_u32(code).unwrap_or(char::REPLACEMENT_CHARACTER)
            }
            _ => return self.fail("an unknown escape"),
        })
    }

    fn hex(&mut self) -> Result<u32, Fail> {
        let digits = self.bytes.get(self.pos..self.pos + 4);
        let code = digits.and_then(|digits| {
            digits
                .iter()
                .try_fold(0, |code, &d| Some(code * 16 + (d as char).to_digit(16)?))
        });
        let Some(code) = code else {
            return self.fail("'\\u' takes four hex digits");
        };
        self.pos += 4;
        Ok(code)
    }

    /// The value here as one of `ty`. What does not fit is an error value in its
    /// place.
    pub fn typed(&mut self, ty: &NqlType, fit: Fit) -> Result<Value, Fail> {
        self.peek();
        let line = self.line_at(self.pos);
        self.typed_at(ty, fit, line, &mut Vec::new())
    }

    fn typed_at<'t>(
        &mut self,
        ty: &'t NqlType,
        fit: Fit,
        line: u64,
        path: &mut Vec<Step<'t>>,
    ) -> Result<Value, Fail> {
        let first = self.peek();
        if first == b'n' {
            self.word("null", Value::Null)?;
            return Ok(if ty.optional {
                Value::Null
            } else {
                let problem = format!("null, and {} is not optional", type_syntax(ty));
                self.wrong(line, path, &problem)
            });
        }
        Ok(match &ty.kind {
            Kind::Primitive(p) if *p.domain() == Domain::Dynamic => self.value()?,
            Kind::Primitive(p) => {
                let value = match first {
                    b'{' | b'[' => {
                        self.skip()?;
                        let found = if first == b'{' { "an object" } else { "a list" };
                        let problem = format!("expected {}, found {found}", p.qualified_name());
                        return Ok(self.wrong(line, path, &problem));
                    }
                    b'-' | b'0'..=b'9' => {
                        let text = self.number()?;
                        match p.domain() {
                            // From the digits, not from a float of them.
                            Domain::Decimal { .. } => match text.parse::<Decimal>() {
                                Ok(decimal) => Value::Decimal(decimal),
                                Err(_) => number_value(text),
                            },
                            _ => number_value(text),
                        }
                    }
                    _ => self.value()?,
                };
                match scalar(value, p, fit) {
                    Ok(value) => value,
                    Err(problem) => self.wrong(line, path, &problem),
                }
            }
            Kind::List(list) => {
                if first != b'[' {
                    let problem = self.expected("a list")?;
                    return Ok(self.wrong(line, path, &problem));
                }
                let mut items = Vec::new();
                self.array(|parser, index| {
                    path.push(Step::Index(index));
                    items.push(parser.typed_at(&list.item, fit, line, path)?);
                    path.pop();
                    Ok(())
                })?;
                Value::List(items)
            }
            Kind::Struct(record) => {
                if first != b'{' {
                    let problem = self.expected("a struct")?;
                    return Ok(self.wrong(line, path, &problem));
                }
                let fields = &record.fields;
                let mut values: Vec<Option<Value>> = vec![None; fields.len()];
                // Keys usually come in the fields' order.
                let mut next = 0;
                self.object(|parser, key| {
                    let index = match fields.get(next) {
                        Some(field) if field.name == key => Some(next),
                        _ => record.field_index(&key),
                    };
                    let Some(index) = index else {
                        return parser.skip();
                    };
                    next = index + 1;
                    let field = &fields[index];
                    path.push(Step::Field(&field.name));
                    values[index] = Some(parser.typed_at(&field.ty, fit, line, path)?);
                    path.pop();
                    Ok(())
                })?;
                let values = values.into_iter().zip(fields).map(|(value, field)| {
                    value.unwrap_or_else(|| {
                        if field.ty.optional {
                            return Value::Null;
                        }
                        path.push(Step::Field(&field.name));
                        let written = type_syntax(&field.ty);
                        let problem = format!("missing, and {written} is not optional");
                        let error = self.wrong(line, path, &problem);
                        path.pop();
                        error
                    })
                });
                Value::Struct(values.collect())
            }
        })
    }

    /// Takes the value here, which is not what was wanted, and says what it is.
    fn expected(&mut self, wanted: &str) -> Result<String, Fail> {
        let found = match self.peek() {
            b'{' => {
                self.skip()?;
                "an object".to_string()
            }
            b'[' => {
                self.skip()?;
                "a list".to_string()
            }
            _ => {
                let start = self.pos;
                self.skip()?;
                self.text[start..self.pos].chars().take(60).collect()
            }
        };
        Ok(format!("expected {wanted}, found {found}"))
    }

    /// The error value in place of one that does not fit.
    fn wrong(&self, line: u64, path: &[Step<'_>], problem: &str) -> Value {
        let mut message = format!("{}:{line}: ", self.name);
        let mut at = String::new();
        for step in path {
            match step {
                Step::Field(name) => {
                    if !at.is_empty() {
                        at.push('.');
                    }
                    at.push_str(name);
                }
                Step::Index(index) => {
                    let _ = write!(at, "[{index}]");
                }
            }
        }
        if !at.is_empty() {
            message.push_str(&at);
            message.push_str(": ");
        }
        message.push_str(problem);
        Value::Error(message.into())
    }
}

/// An integer without fraction or exponent is `Int`, or `Decimal` where it is
/// too large; any other number is a float.
fn number_value(text: &str) -> Value {
    if !text.bytes().any(|b| matches!(b, b'.' | b'e' | b'E')) {
        if let Ok(n) = text.parse::<i64>() {
            return Value::Int(n);
        }
        if let Ok(d) = text.parse::<Decimal>() {
            return Value::Decimal(d);
        }
    }
    Value::Float(text.parse().expect("a JSON number is a float"))
}

fn scalar(value: Value, ty: &PrimitiveType, fit: Fit) -> Result<Value, String> {
    let (to, name) = (ty.domain(), ty.qualified_name());
    let from = natural_domain(&value);
    if fit.strict {
        let fits = matches!(
            (&from, to),
            (Domain::Bool, Domain::Bool)
                | (Domain::Text { .. }, Domain::Text { .. })
                | (Domain::Integer { .. }, Domain::Integer { .. })
                | (
                    Domain::Integer { .. } | Domain::Decimal { .. },
                    Domain::Decimal { .. }
                )
                | (
                    Domain::Integer { .. } | Domain::Decimal { .. } | Domain::Float { .. },
                    Domain::Float { .. }
                )
        );
        if !fits {
            // Nothing converts to `type`, so this only words the refusal.
            return convert(&value, &from, &Domain::Type, name);
        }
    }
    // Text is the common case, and needs no copy.
    if let (Value::Text(_), Domain::Text { max_chars: None }) = (&value, to) {
        return Ok(value);
    }
    ty.read(&value, &from)
}
