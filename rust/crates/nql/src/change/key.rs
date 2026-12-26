//! `Key`: values encoded as bytes whose order is NQL's order of values, in
//! the manner of FoundationDB's tuples. An id, a place and a path are keys.
//!
//! A key is a sequence of components, one per value, and no component is the
//! start of another, so that concatenated keys order component by component.
//! A component is a tag and what follows it:
//!
//! - numbers, of equal value encoded equally: a tag for the sign, the length
//!   of the integer part, the integer part big-endian, the fraction as
//!   base-100 digits plus one, and `0`; a negative number is the complement
//!   of its magnitude. Zero and NaN are a tag alone.
//! - texts and bytes: their bytes with `0` written `0 FF`, then `0 1`.
//! - structs, lists and objects: their components, then `0`. An object's are
//!   its keys and values in key order, the null values left out.
//! - null is after every other value.
//!
//! A descending component ([`Key::ordered`]) has every byte complemented. No
//! tag is the complement of a tag, so a reader tells the two apart.

use std::sync::Arc;

use super::decode::Reader;
use crate::types::order::Order;
use crate::types::value::{format_float, TypeKind, TypeValue, Value};

pub(super) const END: u8 = 0x00;
pub(super) const FALSE: u8 = 0x02;
pub(super) const TRUE: u8 = 0x03;
pub(super) const NEGATIVE: u8 = 0x10;
pub(super) const ZERO: u8 = 0x11;
pub(super) const POSITIVE: u8 = 0x12;
pub(super) const NAN: u8 = 0x13;
pub(super) const TEXT: u8 = 0x20;
pub(super) const BYTES: u8 = 0x21;
pub(super) const DATE: u8 = 0x30;
pub(super) const TIMESTAMP: u8 = 0x31;
pub(super) const STRUCT: u8 = 0x40;
pub(super) const LIST: u8 = 0x41;
pub(super) const OBJECT: u8 = 0x42;
pub(super) const TYPE: u8 = 0x50;
pub(super) const ERROR: u8 = 0x60;
pub(super) const NULL: u8 = 0xFE;

/// The length byte of an infinity, over that of any finite number.
pub(super) const INFINITE: u8 = 0xFF;

/// Values as bytes: equal, ordered and hashed by them.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Key(Arc<[u8]>);

impl Default for Key {
    fn default() -> Key {
        Key::empty()
    }
}

impl Key {
    /// The key of no values.
    pub fn empty() -> Key {
        Key(Arc::from([]))
    }

    /// The key of these values, a component each.
    pub fn of(values: &[&Value]) -> Key {
        let mut out = Vec::new();
        for value in values {
            encode(&mut out, value);
        }
        Key(out.into())
    }

    pub fn of_value(value: &Value) -> Key {
        Key::of(&[value])
    }

    /// The key of a position in a list: that of the integer.
    pub fn index(index: usize) -> Key {
        let mut out = Vec::with_capacity(4);
        integer(&mut out, false, index as u64);
        Key(out.into())
    }

    /// The component of `value` in a sort by `order`: keys compare as
    /// `types::order::compare` does, or the reverse when `descending`. A text of
    /// a one-of type is held by its place, so only `Key::of` keys decode to
    /// their values.
    pub fn ordered(value: &Value, order: &Order, descending: bool) -> Key {
        let mut out = Vec::new();
        encode_ordered(&mut out, value, order);
        if descending {
            out.iter_mut().for_each(|byte| *byte = !*byte);
        }
        Key(out.into())
    }

    /// One component that holds all the components of `parts`: an id or a
    /// place of several parts. Tuples order part by part, a shorter one before
    /// one it starts, and `decode` gives a struct of the parts' values.
    pub fn tuple(parts: &[Key]) -> Key {
        let mut out = vec![STRUCT];
        for part in parts {
            out.extend_from_slice(&part.0);
        }
        out.push(END);
        Key(out.into())
    }

    /// The parts of a tuple: what `tuple` was given, a component each.
    pub fn parts(&self) -> Vec<Key> {
        match &*self.0 {
            [STRUCT, inner @ .., END] => Key(inner.into()).components(),
            _ => panic!("{self} is not a tuple"),
        }
    }

    /// This key's components, then `other`'s.
    pub fn join(&self, other: &Key) -> Key {
        Key([&*self.0, &*other.0].concat().into())
    }

    /// A bound after every key that starts with this one's components; not a
    /// key itself. No component starts with this byte.
    pub(crate) fn after_all(&self) -> Key {
        Key([&*self.0, &[0xFF]].concat().into())
    }

    /// The parts of a component `tuple` made; None for another key.
    pub(crate) fn untuple(&self) -> Option<Vec<Key>> {
        match &*self.0 {
            [STRUCT, parts @ .., END] => Some(Key(parts.into()).components()),
            _ => None,
        }
    }

    /// Whether this key's first components are `prefix`'s.
    pub fn starts_with(&self, prefix: &Key) -> bool {
        self.0.starts_with(&prefix.0)
    }

    /// The components after `prefix`'s; None where it does not start with them.
    pub fn strip_prefix(&self, prefix: &Key) -> Option<Key> {
        self.0.strip_prefix(&*prefix.0).map(|rest| Key(rest.into()))
    }

    /// The bytes, to write a key down with.
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    /// The key of these bytes; None where they are no key's.
    pub fn from_bytes(bytes: &[u8]) -> Option<Key> {
        super::decode::is_key(bytes).then(|| Key(bytes.into()))
    }

    /// The key of bytes that were a key's, as stored: not looked through, since
    /// a sort's keys are not ones [`from_bytes`](Key::from_bytes) takes.
    pub(crate) fn stored(bytes: &[u8]) -> Key {
        Key(bytes.into())
    }

    /// The key split into keys of one component each.
    pub fn components(&self) -> Vec<Key> {
        let mut reader = Reader::new(&self.0);
        let mut components = Vec::new();
        while !reader.is_done() {
            let from = reader.position();
            reader.component();
            components.push(Key(self.0[from..reader.position()].into()));
        }
        components
    }

    /// The number of components.
    pub fn len(&self) -> usize {
        let mut reader = Reader::new(&self.0);
        let mut count = 0;
        while !reader.is_done() {
            reader.component();
            count += 1;
        }
        count
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The values of the components: a number that is an integer of an `i64`
    /// is an `Int`, else a `Decimal` where it fits one, else a `Float`.
    pub fn decode(&self) -> Vec<Value> {
        let mut reader = Reader::new(&self.0);
        let mut values = Vec::new();
        while !reader.is_done() {
            values.push(reader.component());
        }
        values
    }

    /// The position this key is, if it is one component that is a
    /// non-negative integer.
    pub fn as_index(&self) -> Option<usize> {
        match &*self.0 {
            [ZERO] => Some(0),
            [POSITIVE, length, digits @ .., END] if usize::from(*length) == digits.len() => {
                if digits.len() > 8 {
                    return None;
                }
                let index = digits
                    .iter()
                    .fold(0u64, |index, digit| index << 8 | u64::from(*digit));
                usize::try_from(index).ok()
            }
            _ => None,
        }
    }
}

// --- Encoding ----------------------------------------------------------------

fn encode(out: &mut Vec<u8>, value: &Value) {
    match value {
        Value::Null => out.push(NULL),
        Value::Bool(b) => out.push(if *b { TRUE } else { FALSE }),
        Value::Int(n) => integer(out, *n < 0, n.unsigned_abs()),
        Value::Float(x) => float(out, *x),
        Value::Decimal(d) => {
            let magnitude = d.coefficient().unsigned_abs();
            let unit = 10u128.pow(d.scale());
            let (whole, fraction) = (magnitude / unit, magnitude % unit);
            let fraction = match d.scale() as usize {
                0 => String::new(),
                scale => format!("{fraction:0>scale$}"),
            };
            digits(
                out,
                d.is_negative(),
                &whole.to_string(),
                fraction.trim_end_matches('0'),
            );
        }
        Value::Text(text) => escaped(out, TEXT, text.as_bytes()),
        Value::Bytes(bytes) => escaped(out, BYTES, bytes),
        Value::Date(days) => {
            out.push(DATE);
            out.extend((*days as u32 ^ 1 << 31).to_be_bytes());
        }
        Value::Timestamp(t) => {
            out.push(TIMESTAMP);
            out.extend((t.secs as u64 ^ 1 << 63).to_be_bytes());
            out.extend(t.nanos.to_be_bytes());
        }
        Value::Struct(fields) => sequence(out, STRUCT, fields),
        Value::List(items) => sequence(out, LIST, items),
        Value::Object(object) => {
            // In key order, a null as if it were not there.
            let mut entries: Vec<(&str, &Value)> = object
                .iter()
                .filter(|(_, value)| !matches!(value, Value::Null))
                .collect();
            entries.sort_by_key(|(key, _)| *key);
            out.push(OBJECT);
            for (key, value) in entries {
                escaped(out, TEXT, key.as_bytes());
                encode(out, value);
            }
            out.push(END);
        }
        Value::Type(t) => {
            // By its text; the structure after it is what is read back.
            escaped(out, TYPE, t.to_string().as_bytes());
            structure(out, t);
        }
        Value::Error(message) => escaped(out, ERROR, message.as_bytes()),
    }
}

fn encode_ordered(out: &mut Vec<u8>, value: &Value, order: &Order) {
    match (value, order) {
        (Value::Null, _) => out.push(NULL),
        (Value::Text(text), Order::Listed(texts)) => {
            // One past the place; 0 for a text that is not listed, as `compare`.
            let place = texts.iter().position(|listed| listed == text);
            integer(out, false, place.map_or(0, |place| place as u64 + 1));
        }
        (Value::Struct(fields), Order::Fields(orders)) => {
            out.push(STRUCT);
            for (field, order) in fields.iter().zip(orders) {
                encode_ordered(out, field, order);
            }
            out.push(END);
        }
        _ => encode(out, value),
    }
}

fn sequence(out: &mut Vec<u8>, tag: u8, items: &[Value]) {
    out.push(tag);
    for item in items {
        encode(out, item);
    }
    out.push(END);
}

fn escaped(out: &mut Vec<u8>, tag: u8, bytes: &[u8]) {
    out.push(tag);
    for &byte in bytes {
        out.push(byte);
        if byte == 0 {
            out.push(0xFF);
        }
    }
    out.extend([0, 1]);
}

fn structure(out: &mut Vec<u8>, t: &TypeValue) {
    out.push(1 + u8::from(t.optional));
    match &t.kind {
        TypeKind::Primitive(primitive) => escaped(out, 1, primitive.qualified_name().as_bytes()),
        TypeKind::List(item) => {
            out.push(2);
            structure(out, item);
        }
        TypeKind::Struct(fields) => {
            out.push(3);
            for (name, field) in fields {
                escaped(out, 1, name.as_bytes());
                structure(out, field);
            }
            out.push(END);
        }
    }
}

// --- Numbers -----------------------------------------------------------------

/// An integer, without going through its decimal digits.
fn integer(out: &mut Vec<u8>, negative: bool, magnitude: u64) {
    if magnitude == 0 {
        out.push(ZERO);
        return;
    }
    let bytes = magnitude.to_be_bytes();
    let leading = magnitude.leading_zeros() as usize / 8;
    number(out, negative, &bytes[leading..], &[]);
}

/// The shortest decimal that reads back as `x`, as `Decimal::from_f64`.
fn float(out: &mut Vec<u8>, x: f64) {
    if x.is_nan() {
        out.push(NAN);
    } else if x == 0.0 {
        out.push(ZERO);
    } else if x.is_infinite() {
        let infinite = if x < 0.0 {
            [NEGATIVE, !INFINITE]
        } else {
            [POSITIVE, INFINITE]
        };
        out.extend(infinite);
    } else {
        // The digits of `d.ddde<exponent>` or `ddd.ddd`, and where the point is.
        let text = format_float(x.abs());
        let (mantissa, exponent) = text.split_once('e').unwrap_or((&text, "0"));
        let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
        let exponent: i64 = exponent.parse().expect("an exponent is an integer");
        let all = format!("{whole}{fraction}");
        let significant = all.trim_start_matches('0');
        let point = whole.len() as i64 + exponent - (all.len() - significant.len()) as i64;
        let significant = significant.trim_end_matches('0');

        // The integer part and the fraction, on either side of the point.
        let length = significant.len() as i64;
        let (whole, fraction) = if point <= 0 {
            let zeros = "0".repeat((-point) as usize);
            (String::new(), zeros + significant)
        } else if point >= length {
            let zeros = "0".repeat((point - length) as usize);
            (significant.to_string() + &zeros, String::new())
        } else {
            let (whole, fraction) = significant.split_at(point as usize);
            (whole.to_string(), fraction.to_string())
        };
        digits(out, x < 0.0, &whole, &fraction);
    }
}

/// A number of the decimal digits of its integer part and of its fraction,
/// which ends in no zero.
fn digits(out: &mut Vec<u8>, negative: bool, whole: &str, fraction: &str) {
    // The integer part in base 256, least byte first.
    let mut bytes: Vec<u8> = Vec::new();
    for digit in whole.bytes() {
        let mut carry = u32::from(digit - b'0');
        for byte in &mut bytes {
            carry += u32::from(*byte) * 10;
            *byte = carry as u8;
            carry >>= 8;
        }
        while carry > 0 {
            bytes.push(carry as u8);
            carry >>= 8;
        }
    }
    bytes.reverse();

    // The fraction in base 100.
    let pairs: Vec<u8> = fraction
        .as_bytes()
        .chunks(2)
        .map(|pair| {
            let digit = |at: usize| pair.get(at).map_or(0, |d| d - b'0');
            digit(0) * 10 + digit(1) + 1
        })
        .collect();

    if bytes.is_empty() && pairs.is_empty() {
        out.push(ZERO);
        return;
    }
    number(out, negative, &bytes, &pairs);
}

fn number(out: &mut Vec<u8>, negative: bool, whole: &[u8], fraction: &[u8]) {
    out.push(if negative { NEGATIVE } else { POSITIVE });
    let from = out.len();
    let length = u8::try_from(whole.len()).expect("a float has under 255 bytes");
    out.push(length);
    out.extend_from_slice(whole);
    out.extend_from_slice(fraction);
    out.push(END);
    if negative {
        out[from..].iter_mut().for_each(|byte| *byte = !*byte);
    }
}
