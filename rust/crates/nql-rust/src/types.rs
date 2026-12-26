//! Which NQL type each Rust type is.
//!
//! The integers and `f32` have types of the package, since no standard type has
//! their values; `bool`, `f64`, `String`, [`Bytes`] and `SystemTime` are
//! exactly `bool`, `float`, `text`, `bytes` and `timestamp`. Signed integers do
//! arithmetic in `rust.i64`, unsigned ones in `rust.u64`. `usize` and `isize`
//! are the integers of the target's width.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use nql::package::prelude::*;
use nql::types::decimal::Decimal;
use nql::types::time::Timestamp;

use crate::plan::{scalar, At, Checked, Nql, Plan};

/// The integer types of the package, by name, with their bounds and size.
pub const INTEGERS: [(&str, i128, i128, u8); 8] = [
    ("i8", i8::MIN as i128, i8::MAX as i128, 1),
    ("i16", i16::MIN as i128, i16::MAX as i128, 2),
    ("i32", i32::MIN as i128, i32::MAX as i128, 4),
    ("i64", i64::MIN as i128, i64::MAX as i128, 8),
    ("u8", 0, u8::MAX as i128, 1),
    ("u16", 0, u16::MAX as i128, 2),
    ("u32", 0, u32::MAX as i128, 4),
    ("u64", 0, u64::MAX as i128, 8),
];

fn integer(name: &str) -> PrimitiveType {
    let (_, min, max, bytes) = INTEGERS
        .into_iter()
        .find(|(n, ..)| *n == name)
        .expect("an integer of the package");
    let storage = if min < 0 {
        Storage::Int { bytes }
    } else {
        Storage::UInt { bytes }
    };
    let ty = PrimitiveType::of_package("rust", name, Domain::Integer { min, max }, storage);
    let widest = if min < 0 { "i64" } else { "u64" };
    if name == widest {
        ty
    } else {
        ty.widening_to(&integer(widest))
    }
}

fn float32() -> PrimitiveType {
    PrimitiveType::of_package(
        "rust",
        "f32",
        Domain::Float { bits: 32 },
        Storage::Float { bytes: 4 },
    )
    .widening_to(&PrimitiveType::new("float"))
}

pub(crate) fn all() -> Vec<PrimitiveType> {
    let mut types: Vec<PrimitiveType> = INTEGERS.iter().map(|(n, ..)| integer(n)).collect();
    types.push(float32());
    types
}

/// A struct of a derived type's fields.
pub fn structure(fields: Vec<(&str, NqlType)>) -> NqlType {
    let fields = fields.into_iter().map(|(name, ty)| field(name, ty));
    NqlType::structure(fields.collect(), false)
}

/// The type of an enum: one of its variants' names.
pub fn enumeration(name: &str, variants: &[&str]) -> NqlType {
    let texts = variants.iter().map(|v| (*v).into()).collect();
    primitive(&PrimitiveType::of_package(
        "rust",
        name,
        Domain::OneOf(texts),
        Storage::Utf8,
    ))
}

#[cfg(not(target_pointer_width = "64"))]
use std::primitive::{i32 as SignedWord, u32 as UnsignedWord};
/// What `usize` and `isize` are, which have the values of the target's word.
#[cfg(target_pointer_width = "64")]
use std::primitive::{i64 as SignedWord, u64 as UnsignedWord};

const UNSIGNED_WORD: &str = if usize::BITS == 64 { "u64" } else { "u32" };
const SIGNED_WORD: &str = if usize::BITS == 64 { "i64" } else { "i32" };

macro_rules! integers {
    ($($rust:ident as $nql:expr => $value:expr),*) => {$(
        impl Nql for $rust {
            fn nql_type() -> NqlType {
                primitive(&integer($nql))
            }

            fn to_value(&self) -> Value {
                let value: fn($rust) -> Value = $value;
                value(*self)
            }

            fn plan(ty: &NqlType, at: &At) -> Checked<Plan<Self>> {
                scalar(ty, at, stringify!($rust), &Self::nql_type(), |value| match value {
                    Value::Int(n) => $rust::try_from(n).ok(),
                    Value::Decimal(d) => $rust::try_from(d.to_i128()?).ok(),
                    _ => None,
                })
            }
        }
    )*};
}

integers!(
    i8 as "i8" => |n| Value::Int(n.into()),
    i16 as "i16" => |n| Value::Int(n.into()),
    i32 as "i32" => |n| Value::Int(n.into()),
    i64 as "i64" => Value::Int,
    u8 as "u8" => |n| Value::Int(n.into()),
    u16 as "u16" => |n| Value::Int(n.into()),
    u32 as "u32" => |n| Value::Int(n.into()),
    // A type whose values go beyond `i64` holds them all as decimals.
    u64 as "u64" => |n| Value::Decimal(Decimal::from_i128(n.into())),
    usize as UNSIGNED_WORD => |n| (n as UnsignedWord).to_value(),
    isize as SIGNED_WORD => |n| (n as SignedWord).to_value()
);

impl Nql for bool {
    fn nql_type() -> NqlType {
        primitive(&PrimitiveType::bool())
    }

    fn to_value(&self) -> Value {
        Value::Bool(*self)
    }

    fn plan(ty: &NqlType, at: &At) -> Checked<Plan<Self>> {
        scalar(ty, at, "bool", &Self::nql_type(), |value| match value {
            Value::Bool(b) => Some(b),
            _ => None,
        })
    }
}

impl Nql for f64 {
    fn nql_type() -> NqlType {
        primitive(&PrimitiveType::new("float"))
    }

    fn to_value(&self) -> Value {
        Value::Float(*self)
    }

    fn plan(ty: &NqlType, at: &At) -> Checked<Plan<Self>> {
        scalar(ty, at, "f64", &Self::nql_type(), |value| match value {
            Value::Float(x) => Some(x),
            _ => None,
        })
    }
}

impl Nql for f32 {
    fn nql_type() -> NqlType {
        primitive(&float32())
    }

    fn to_value(&self) -> Value {
        Value::Float(f64::from(*self))
    }

    fn plan(ty: &NqlType, at: &At) -> Checked<Plan<Self>> {
        scalar(ty, at, "f32", &Self::nql_type(), |value| match value {
            Value::Float(x) => Some(x as f32),
            _ => None,
        })
    }
}

impl Nql for String {
    fn nql_type() -> NqlType {
        primitive(&PrimitiveType::new("text"))
    }

    fn to_value(&self) -> Value {
        Value::Text(self.as_str().into())
    }

    fn plan(ty: &NqlType, at: &At) -> Checked<Plan<Self>> {
        scalar(ty, at, "String", &Self::nql_type(), |value| match value {
            Value::Text(text) => Some(text.to_string()),
            _ => None,
        })
    }
}

impl Nql for Decimal {
    fn nql_type() -> NqlType {
        primitive(&PrimitiveType::new("decimal"))
    }

    fn to_value(&self) -> Value {
        Value::Decimal(*self)
    }

    fn plan(ty: &NqlType, at: &At) -> Checked<Plan<Self>> {
        scalar(ty, at, "Decimal", &Self::nql_type(), |value| match value {
            Value::Decimal(d) => Some(d),
            _ => None,
        })
    }
}

/// `bytes`; a `Vec<u8>` is a list of `rust.u8`, as any `Vec` is a list.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Bytes(pub Vec<u8>);

impl Nql for Bytes {
    fn nql_type() -> NqlType {
        primitive(&PrimitiveType::new("bytes"))
    }

    fn to_value(&self) -> Value {
        Value::Bytes(self.0.as_slice().into())
    }

    fn plan(ty: &NqlType, at: &At) -> Checked<Plan<Self>> {
        scalar(ty, at, "Bytes", &Self::nql_type(), |value| match value {
            Value::Bytes(b) => Some(Bytes(b.to_vec())),
            _ => None,
        })
    }
}

impl Nql for SystemTime {
    fn nql_type() -> NqlType {
        primitive(&PrimitiveType::new("timestamp"))
    }

    /// An error value for a time no timestamp holds.
    fn to_value(&self) -> Value {
        let (secs, nanos) = match self.duration_since(UNIX_EPOCH) {
            Ok(after) => (i64::try_from(after.as_secs()).ok(), after.subsec_nanos()),
            Err(before) => {
                let before = before.duration();
                let whole = i64::try_from(before.as_secs()).ok().map(|s| -s);
                match before.subsec_nanos() {
                    0 => (whole, 0),
                    nanos => (whole.map(|s| s - 1), 1_000_000_000 - nanos),
                }
            }
        };
        secs.and_then(|secs| Timestamp::new(secs, nanos)).map_or(
            Value::Error("a time beyond what a timestamp holds".into()),
            Value::Timestamp,
        )
    }

    fn plan(ty: &NqlType, at: &At) -> Checked<Plan<Self>> {
        scalar(ty, at, "SystemTime", &Self::nql_type(), |value| {
            let Value::Timestamp(t) = value else {
                return None;
            };
            let whole = Duration::from_secs(t.secs.unsigned_abs());
            let second = if t.secs < 0 {
                UNIX_EPOCH.checked_sub(whole)
            } else {
                UNIX_EPOCH.checked_add(whole)
            };
            second?.checked_add(Duration::from_nanos(t.nanos.into()))
        })
    }
}
