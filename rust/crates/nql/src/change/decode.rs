//! Reading a `Key` back, and writing it for a person.

use std::fmt;
use std::sync::Arc;

use super::key::*;
use crate::types::decimal::Decimal;
use crate::types::element::PrimitiveType;
use crate::types::time::Timestamp;
use crate::types::value::{format_float, format_literal, Object, TypeKind, TypeValue, Value};

/// Reads the components of a key's bytes, which the crate made: bytes that are
/// no key are a panic.
pub(super) struct Reader<'a> {
    bytes: &'a [u8],
    position: usize,
    /// `0xFF` within a descending component, whose bytes are complemented.
    flip: u8,
}

impl<'a> Reader<'a> {
    pub(super) fn new(bytes: &'a [u8]) -> Reader<'a> {
        Reader {
            bytes,
            position: 0,
            flip: 0,
        }
    }

    pub(super) fn is_done(&self) -> bool {
        self.position == self.bytes.len()
    }

    pub(super) fn position(&self) -> usize {
        self.position
    }

    /// The next component's value.
    pub(super) fn component(&mut self) -> Value {
        let tag = self.bytes[self.position];
        self.flip = flip_of(tag);
        let tag = self.byte();
        self.value(tag)
    }

    fn byte(&mut self) -> u8 {
        let byte = self.bytes[self.position] ^ self.flip;
        self.position += 1;
        byte
    }

    fn array<const N: usize>(&mut self) -> [u8; N] {
        std::array::from_fn(|_| self.byte())
    }

    fn value(&mut self, tag: u8) -> Value {
        match tag {
            NULL => Value::Null,
            FALSE => Value::Bool(false),
            TRUE => Value::Bool(true),
            ZERO => Value::Int(0),
            NAN => Value::Float(f64::NAN),
            NEGATIVE => self.number(true),
            POSITIVE => self.number(false),
            TEXT => Value::Text(self.text()),
            BYTES => Value::Bytes(self.escaped().into()),
            DATE => Value::Date((u32::from_be_bytes(self.array()) ^ 1 << 31) as i32),
            TIMESTAMP => {
                let secs = (u64::from_be_bytes(self.array()) ^ 1 << 63) as i64;
                let nanos = u32::from_be_bytes(self.array());
                Value::Timestamp(Timestamp { secs, nanos })
            }
            STRUCT => Value::Struct(self.sequence()),
            LIST => Value::List(self.sequence()),
            OBJECT => {
                let mut entries = Vec::new();
                loop {
                    let tag = self.byte();
                    if tag == END {
                        break;
                    }
                    assert_eq!(tag, TEXT, "an object's key is a text");
                    let key = self.text();
                    let tag = self.byte();
                    entries.push((key, self.value(tag)));
                }
                Value::Object(Arc::new(Object::from_pairs(entries)))
            }
            TYPE => {
                self.escaped();
                Value::Type(Arc::new(self.structure()))
            }
            ERROR => Value::Error(self.text()),
            other => panic!("no component has the tag {other:#x}"),
        }
    }

    fn sequence(&mut self) -> Vec<Value> {
        let mut items = Vec::new();
        loop {
            // An item of a tuple may be descending where the tuple is not.
            let outer = self.flip;
            if self.bytes[self.position] ^ outer == END {
                self.position += 1;
                return items;
            }
            items.push(self.component());
            self.flip = outer;
        }
    }

    fn escaped(&mut self) -> Vec<u8> {
        let mut bytes = Vec::new();
        loop {
            match self.byte() {
                0 => match self.byte() {
                    0xFF => bytes.push(0),
                    _ => return bytes,
                },
                byte => bytes.push(byte),
            }
        }
    }

    fn text(&mut self) -> Arc<str> {
        String::from_utf8(self.escaped())
            .expect("a text is UTF-8")
            .into()
    }

    fn structure(&mut self) -> TypeValue {
        let optional = self.byte() == 2;
        let kind = match self.byte() {
            1 => TypeKind::Primitive(PrimitiveType::new(&self.text())),
            2 => TypeKind::List(Arc::new(self.structure())),
            _ => {
                let mut fields = Vec::new();
                while self.byte() != END {
                    let name = self.text();
                    fields.push((name, self.structure()));
                }
                TypeKind::Struct(fields)
            }
        };
        TypeValue { kind, optional }
    }

    /// A number after its sign's tag.
    fn number(&mut self, negative: bool) -> Value {
        // A negative number's bytes after the tag are complemented.
        let outer = self.flip;
        if negative {
            self.flip = !outer;
        }
        let value = self.magnitude(negative);
        self.flip = outer;
        value
    }

    fn magnitude(&mut self, negative: bool) -> Value {
        let length = self.byte();
        if length == INFINITE {
            let infinite = if negative {
                f64::NEG_INFINITY
            } else {
                f64::INFINITY
            };
            return Value::Float(infinite);
        }
        let whole: Vec<u8> = (0..length).map(|_| self.byte()).collect();
        let mut fraction = Vec::new();
        loop {
            match self.byte() {
                END => break,
                pair => fraction.push(pair - 1),
            }
        }

        // A small integer, without going through its digits.
        if fraction.is_empty() && whole.len() <= 8 {
            let magnitude = whole
                .iter()
                .fold(0u64, |sum, byte| sum << 8 | u64::from(*byte));
            let signed = if negative {
                -i128::from(magnitude)
            } else {
                i128::from(magnitude)
            };
            return match i64::try_from(signed) {
                Ok(n) => Value::Int(n),
                Err(_) => Value::Decimal(Decimal::from_i128(signed)),
            };
        }

        // The decimal text of the number.
        let mut text = String::from(if negative { "-" } else { "" });
        text.push_str(&decimal_digits(whole));
        if !fraction.is_empty() {
            text.push('.');
            for pair in fraction {
                text.push_str(&format!("{pair:02}"));
            }
            text.truncate(text.trim_end_matches('0').len());
        }
        match text.parse::<Decimal>() {
            Ok(d) => match d.to_i128().and_then(|n| i64::try_from(n).ok()) {
                Some(n) => Value::Int(n),
                None => Value::Decimal(d),
            },
            Err(_) => Value::Float(text.parse().expect("a number is a float")),
        }
    }
}

/// Whether `bytes` are components one after another, which `Reader` can read:
/// it panics on what is not, so this reads them and says whether it did.
pub(super) fn is_key(bytes: &[u8]) -> bool {
    let mut at = 0;
    while at < bytes.len() {
        let mut check = Check {
            bytes,
            at: &mut at,
            flip: 0,
        };
        if check.next(0).is_none() {
            return false;
        }
    }
    true
}

/// `0xFF` where the component that starts with `byte` is descending.
fn flip_of(byte: u8) -> u8 {
    const COMPLEMENTED_NULL: u8 = !NULL;
    match byte {
        NULL => 0,
        COMPLEMENTED_NULL | 0x80.. => 0xFF,
        _ => 0,
    }
}

/// A walk of one component that stops, rather than panics, at a wrong byte.
struct Check<'a, 'p> {
    bytes: &'a [u8],
    at: &'p mut usize,
    flip: u8,
}

impl Check<'_, '_> {
    fn byte(&mut self) -> Option<u8> {
        let byte = self.bytes.get(*self.at)? ^ self.flip;
        *self.at += 1;
        Some(byte)
    }

    fn skip(&mut self, n: usize) -> Option<()> {
        (0..n).try_for_each(|_| self.byte().map(drop))
    }

    /// The next component, ascending or descending as its tag says.
    fn next(&mut self, depth: u32) -> Option<()> {
        self.flip = flip_of(*self.bytes.get(*self.at)?);
        self.component(depth)
    }

    fn component(&mut self, depth: u32) -> Option<()> {
        let tag = self.byte()?;
        self.value(tag, depth)
    }

    fn value(&mut self, tag: u8, depth: u32) -> Option<()> {
        if depth > 600 {
            return None;
        }
        match tag {
            NULL | FALSE | TRUE | ZERO | NAN => Some(()),
            NEGATIVE | POSITIVE => {
                let outer = self.flip;
                if tag == NEGATIVE {
                    self.flip = !outer;
                }
                let length = self.byte()?;
                if length != INFINITE {
                    self.skip(usize::from(length))?;
                    loop {
                        match self.byte()? {
                            END => break,
                            pair if pair > 100 => return None,
                            _ => {}
                        }
                    }
                }
                self.flip = outer;
                Some(())
            }
            TEXT | ERROR => std::str::from_utf8(&self.escaped()?).ok().map(drop),
            BYTES => self.escaped().map(drop),
            DATE => self.skip(4),
            TIMESTAMP => self.skip(12),
            STRUCT | LIST => loop {
                // An item of a tuple may be descending where the tuple is not.
                let outer = self.flip;
                if self.bytes.get(*self.at)? ^ outer == END {
                    *self.at += 1;
                    break Some(());
                }
                self.next(depth + 1)?;
                self.flip = outer;
            },
            OBJECT => loop {
                match self.byte()? {
                    END => break Some(()),
                    TEXT => {
                        std::str::from_utf8(&self.escaped()?).ok()?;
                        self.component(depth + 1)?;
                    }
                    _ => break None,
                }
            },
            TYPE => {
                self.escaped()?;
                self.structure(depth)
            }
            _ => None,
        }
    }

    fn structure(&mut self, depth: u32) -> Option<()> {
        if depth > 600 {
            return None;
        }
        self.byte()?;
        match self.byte()? {
            1 => std::str::from_utf8(&self.escaped()?).ok().map(drop),
            2 => self.structure(depth + 1),
            _ => loop {
                if self.byte()? == END {
                    break Some(());
                }
                std::str::from_utf8(&self.escaped()?).ok()?;
                self.structure(depth + 1)?;
            },
        }
    }

    fn escaped(&mut self) -> Option<Vec<u8>> {
        let mut out = Vec::new();
        loop {
            match self.byte()? {
                0 => match self.byte()? {
                    0xFF => out.push(0),
                    _ => return Some(out),
                },
                byte => out.push(byte),
            }
        }
    }
}

/// The decimal digits of an integer of big-endian bytes.
fn decimal_digits(mut bytes: Vec<u8>) -> String {
    let mut digits = Vec::new();
    while bytes.iter().any(|byte| *byte != 0) {
        let mut remainder = 0u32;
        for byte in &mut bytes {
            let part = remainder << 8 | u32::from(*byte);
            *byte = (part / 10) as u8;
            remainder = part % 10;
        }
        digits.push(b'0' + remainder as u8);
    }
    if digits.is_empty() {
        digits.push(b'0');
    }
    digits.reverse();
    String::from_utf8(digits).expect("digits are ASCII")
}

/// `7`, or `(7, "SKU-1")` for other than one component.
impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &*self.decode() {
            [value] => write_value(f, value),
            values => write_all(f, "(", values, ")"),
        }
    }
}

impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Key({self})")
    }
}

fn write_all(f: &mut fmt::Formatter<'_>, open: &str, values: &[Value], close: &str) -> fmt::Result {
    f.write_str(open)?;
    for (index, value) in values.iter().enumerate() {
        if index > 0 {
            f.write_str(", ")?;
        }
        write_value(f, value)?;
    }
    f.write_str(close)
}

fn write_value(f: &mut fmt::Formatter<'_>, value: &Value) -> fmt::Result {
    match value {
        Value::Null => f.write_str("null"),
        Value::Float(x) => f.write_str(&format_float(*x)),
        Value::Struct(fields) => write_all(f, "{", fields, "}"),
        Value::List(items) => write_all(f, "[", items, "]"),
        Value::Object(object) => {
            f.write_str("{")?;
            for (index, (key, value)) in object.iter().enumerate() {
                if index > 0 {
                    f.write_str(", ")?;
                }
                write!(f, "{}: ", format_literal(&Value::Text(key.into())))?;
                write_value(f, value)?;
            }
            f.write_str("}")
        }
        Value::Error(message) => {
            let message = format_literal(&Value::Text(message.clone()));
            write!(f, "error({message})")
        }
        literal => f.write_str(&format_literal(literal)),
    }
}
