//! `Held`, `Change` and values as bytes, to be stored and read back exactly: a
//! float by its bits, a decimal by its digits and scale, a list by the ids and
//! places of its elements. The first byte is the format's [`VERSION`].
//!
//! Not an order: a [`Key`] is one, and is written as its own bytes.

use std::sync::Arc;

use super::{Change, Entry, Held, Key, ListChange, Rows};
use crate::types::decimal::Decimal;
use crate::types::time::Timestamp;
use crate::types::value::{Object, Value};

pub const VERSION: u8 = 1;

/// Deeper than this is not a value anything here made.
const DEPTH: u32 = 512;

/// Writes values one after the other.
pub struct Writer(Vec<u8>);

impl Default for Writer {
    fn default() -> Writer {
        Writer(vec![VERSION])
    }
}

impl Writer {
    pub fn finish(self) -> Vec<u8> {
        self.0
    }

    pub fn number(&mut self, mut n: u64) {
        while n >= 0x80 {
            self.0.push(n as u8 | 0x80);
            n >>= 7;
        }
        self.0.push(n as u8);
    }

    fn signed(&mut self, n: i64) {
        self.number(((n << 1) ^ (n >> 63)) as u64);
    }

    pub fn bytes(&mut self, bytes: &[u8]) {
        self.number(bytes.len() as u64);
        self.0.extend_from_slice(bytes);
    }

    pub fn key(&mut self, key: &Key) {
        self.bytes(key.as_bytes());
    }

    fn some_key(&mut self, key: &Option<Key>) {
        match key {
            Some(key) => {
                self.0.push(1);
                self.key(key);
            }
            None => self.0.push(0),
        }
    }

    pub fn value(&mut self, value: &Value) {
        match value {
            Value::Null => self.0.push(0),
            Value::Bool(b) => self.0.extend([1, u8::from(*b)]),
            Value::Int(n) => {
                self.0.push(2);
                self.signed(*n);
            }
            Value::Float(x) => {
                self.0.push(3);
                self.0.extend(x.to_bits().to_le_bytes());
            }
            Value::Decimal(d) => {
                self.0.push(4);
                self.0.extend(d.coefficient().to_le_bytes());
                self.number(d.scale().into());
            }
            Value::Text(text) => {
                self.0.push(5);
                self.bytes(text.as_bytes());
            }
            Value::Bytes(bytes) => {
                self.0.push(6);
                self.bytes(bytes);
            }
            Value::Date(days) => {
                self.0.push(7);
                self.signed((*days).into());
            }
            Value::Timestamp(t) => {
                self.0.push(8);
                self.signed(t.secs);
                self.number(t.nanos.into());
            }
            Value::Struct(fields) => self.values(9, fields),
            Value::List(items) => self.values(10, items),
            // A type is read back as a key of it is.
            Value::Type(_) => {
                self.0.push(11);
                self.key(&Key::of_value(value));
            }
            Value::Object(object) => {
                self.0.push(12);
                self.number(object.len() as u64);
                for (key, value) in object.iter() {
                    self.bytes(key.as_bytes());
                    self.value(value);
                }
            }
            Value::Error(message) => {
                self.0.push(13);
                self.bytes(message.as_bytes());
            }
        }
    }

    fn values(&mut self, tag: u8, values: &[Value]) {
        self.0.push(tag);
        self.number(values.len() as u64);
        for value in values {
            self.value(value);
        }
    }

    pub fn held(&mut self, held: &Held) {
        match held {
            Held::Value(value) => {
                self.0.push(0);
                self.value(value);
            }
            Held::Struct(fields) => {
                self.0.push(1);
                self.number(fields.len() as u64);
                for field in fields.iter() {
                    self.held(field);
                }
            }
            Held::List(rows) => {
                let indexed = rows
                    .iter()
                    .enumerate()
                    .all(|(at, (id, place, _))| id == place && id.as_index() == Some(at));
                self.0.push(if indexed { 2 } else { 3 });
                self.number(rows.len() as u64);
                for (id, place, value) in rows.iter() {
                    if !indexed {
                        self.key(&id);
                        self.some_key(&(place != id).then_some(place));
                    }
                    self.held(value);
                }
            }
        }
    }

    pub fn change(&mut self, change: &Change) {
        match change {
            Change::Set(value) => {
                self.0.push(0);
                self.held(value);
            }
            Change::Struct(fields) => {
                self.0.push(1);
                self.number(fields.len() as u64);
                for (field, change) in fields {
                    self.number((*field).into());
                    self.change(change);
                }
            }
            Change::Object(entries) => {
                self.0.push(2);
                self.number(entries.len() as u64);
                for (key, change) in entries {
                    self.bytes(key.as_bytes());
                    match change {
                        Some(change) => {
                            self.0.push(1);
                            self.change(change);
                        }
                        None => self.0.push(0),
                    }
                }
            }
            Change::List(list) => {
                self.0.push(3);
                self.number(list.entries().len() as u64);
                for (id, entry) in list.entries() {
                    self.key(id);
                    match entry {
                        Entry::Insert { place, value } => {
                            self.0.push(0);
                            self.some_key(place);
                            self.held(value);
                        }
                        Entry::Update { place, change } => {
                            self.0.push(1);
                            self.some_key(place);
                            match change {
                                Some(change) => {
                                    self.0.push(1);
                                    self.change(change);
                                }
                                None => self.0.push(0),
                            }
                        }
                        Entry::Remove => self.0.push(2),
                    }
                }
            }
        }
    }
}

/// Reads back what a [`Writer`] wrote. Every method gives None for bytes that
/// are not that.
pub struct Reader<'b> {
    bytes: &'b [u8],
    depth: u32,
}

impl<'b> Reader<'b> {
    /// None for bytes of another version.
    pub fn new(bytes: &'b [u8]) -> Option<Reader<'b>> {
        let (&version, bytes) = bytes.split_first()?;
        (version == VERSION).then_some(Reader { bytes, depth: 0 })
    }

    pub fn is_done(&self) -> bool {
        self.bytes.is_empty()
    }

    fn take(&mut self, count: usize) -> Option<&'b [u8]> {
        let (taken, rest) = self.bytes.split_at_checked(count)?;
        self.bytes = rest;
        Some(taken)
    }

    fn byte(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }

    pub fn number(&mut self) -> Option<u64> {
        let mut n = 0;
        for shift in (0..64).step_by(7) {
            let byte = self.byte()?;
            n |= u64::from(byte & 0x7F) << shift;
            if byte < 0x80 {
                return Some(n);
            }
        }
        None
    }

    fn signed(&mut self) -> Option<i64> {
        let n = self.number()?;
        Some((n >> 1) as i64 ^ -((n & 1) as i64))
    }

    /// A count of things that each take a byte at least.
    fn count(&mut self) -> Option<usize> {
        let count = usize::try_from(self.number()?).ok()?;
        (count <= self.bytes.len()).then_some(count)
    }

    pub fn bytes(&mut self) -> Option<&'b [u8]> {
        let count = self.count()?;
        self.take(count)
    }

    fn text(&mut self) -> Option<Arc<str>> {
        std::str::from_utf8(self.bytes()?).ok().map(Arc::from)
    }

    /// A key as it was written: its bytes are not looked through.
    pub fn key(&mut self) -> Option<Key> {
        self.bytes().map(Key::stored)
    }

    fn some_key(&mut self) -> Option<Option<Key>> {
        match self.byte()? {
            0 => Some(None),
            1 => self.key().map(Some),
            _ => None,
        }
    }

    /// Reads one level further in.
    fn inside<T>(&mut self, read: impl FnOnce(&mut Self) -> Option<T>) -> Option<T> {
        if self.depth == DEPTH {
            return None;
        }
        self.depth += 1;
        let found = read(self);
        self.depth -= 1;
        found
    }

    fn several<T>(&mut self, mut one: impl FnMut(&mut Self) -> Option<T>) -> Option<Vec<T>> {
        let count = self.count()?;
        let mut all = Vec::with_capacity(count);
        for _ in 0..count {
            all.push(self.inside(&mut one)?);
        }
        Some(all)
    }

    pub fn value(&mut self) -> Option<Value> {
        Some(match self.byte()? {
            0 => Value::Null,
            1 => Value::Bool(self.byte()? != 0),
            2 => Value::Int(self.signed()?),
            3 => {
                let bits = self.take(8)?.try_into().ok()?;
                Value::Float(f64::from_bits(u64::from_le_bytes(bits)))
            }
            4 => {
                let coefficient = i128::from_le_bytes(self.take(16)?.try_into().ok()?);
                let scale = u32::try_from(self.number()?).ok()?;
                Value::Decimal(Decimal::from_parts(coefficient, scale)?)
            }
            5 => Value::Text(self.text()?),
            6 => Value::Bytes(self.bytes()?.into()),
            7 => Value::Date(i32::try_from(self.signed()?).ok()?),
            8 => Value::Timestamp(Timestamp {
                secs: self.signed()?,
                nanos: u32::try_from(self.number()?).ok()?,
            }),
            9 => Value::Struct(self.several(Self::value)?),
            10 => Value::List(self.several(Self::value)?),
            11 => {
                let found = Key::from_bytes(self.bytes()?)?.decode().pop()?;
                matches!(found, Value::Type(_)).then_some(found)?
            }
            12 => {
                let entries = self.several(|r| Some((r.text()?, r.value()?)))?;
                Value::Object(Arc::new(Object::from_pairs(entries)))
            }
            13 => Value::Error(self.text()?),
            _ => return None,
        })
    }

    pub fn held(&mut self) -> Option<Held> {
        Some(match self.byte()? {
            0 => Held::Value(self.value()?),
            1 => Held::Struct(self.several(Self::held)?.into()),
            2 => Held::List(Rows::from_items(self.several(Self::held)?)),
            3 => {
                let rows = self.several(|r| {
                    let id = r.key()?;
                    let place = r.some_key()?.unwrap_or_else(|| id.clone());
                    Some((id, place, r.held()?))
                })?;
                let mut ids: Vec<&Key> = rows.iter().map(|row| &row.0).collect();
                let mut places: Vec<&Key> = rows.iter().map(|row| &row.1).collect();
                ids.sort();
                places.sort();
                let repeated = |keys: &[&Key]| keys.windows(2).any(|pair| pair[0] == pair[1]);
                if repeated(&ids) || repeated(&places) {
                    return None;
                }
                Held::List(Rows::from_keyed(rows))
            }
            _ => return None,
        })
    }

    pub fn change(&mut self) -> Option<Change> {
        Some(match self.byte()? {
            0 => Change::Set(self.held()?),
            1 => Change::Struct(self.several(|r| {
                let field = u32::try_from(r.number()?).ok()?;
                Some((field, r.change()?))
            })?),
            2 => Change::Object(self.several(|r| {
                let key = r.text()?;
                let change = match r.byte()? {
                    0 => None,
                    _ => Some(r.change()?),
                };
                Some((key, change))
            })?),
            3 => {
                let entries = self.several(|r| {
                    let id = r.key()?;
                    let entry = match r.byte()? {
                        0 => Entry::Insert {
                            place: r.some_key()?,
                            value: r.held()?,
                        },
                        1 => Entry::Update {
                            place: r.some_key()?,
                            change: match r.byte()? {
                                0 => None,
                                _ => Some(r.change()?),
                            },
                        },
                        2 => Entry::Remove,
                        _ => return None,
                    };
                    Some((id, entry))
                })?;
                let ordered = entries.windows(2).all(|pair| pair[0].0 < pair[1].0);
                Change::List(ordered.then_some(ListChange { entries })?)
            }
            _ => return None,
        })
    }
}

/// What `write` writes, as bytes.
pub fn encode(write: impl FnOnce(&mut Writer)) -> Vec<u8> {
    let mut writer = Writer::default();
    write(&mut writer);
    writer.finish()
}

/// What `read` reads of all of `bytes`; None where they are not that.
pub fn decode<'b, T>(
    bytes: &'b [u8],
    read: impl FnOnce(&mut Reader<'b>) -> Option<T>,
) -> Option<T> {
    let mut reader = Reader::new(bytes)?;
    let found = read(&mut reader)?;
    reader.is_done().then_some(found)
}
