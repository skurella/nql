//! NQL's types for Postgres's.

use nql::package::prelude::*;

fn of(name: &str, domain: Domain, storage: Storage) -> PrimitiveType {
    PrimitiveType::of_package("postgres", name, domain, storage)
}

fn integer(name: &str, bytes: u8) -> PrimitiveType {
    let max = (1i128 << (8 * u32::from(bytes) - 1)) - 1;
    of(
        name,
        Domain::Integer { min: -max - 1, max },
        Storage::Int { bytes },
    )
}

pub fn int2() -> PrimitiveType {
    integer("int2", 2).widening_to(&int8())
}

pub fn int4() -> PrimitiveType {
    integer("int4", 4).widening_to(&int8())
}

pub fn int8() -> PrimitiveType {
    integer("int8", 8)
}

/// `numeric`, or `numeric(p,s)` where both are given and NQL has such a
/// decimal.
pub fn numeric(limits: Option<(u32, u32)>) -> PrimitiveType {
    let unbounded = of("numeric", Domain::decimal(), Storage::Decimal { bytes: 16 });
    match limits {
        Some((precision, scale)) if precision <= 38 && scale <= precision => of(
            &format!("numeric({precision},{scale})"),
            Domain::Decimal {
                precision: Some(precision),
                scale: Some(scale),
            },
            Storage::Decimal { bytes: 16 },
        )
        .widening_to(&unbounded),
        _ => unbounded,
    }
}

pub fn float4() -> PrimitiveType {
    of(
        "float4",
        Domain::Float { bits: 32 },
        Storage::Float { bytes: 4 },
    )
    .widening_to(&float8())
}

pub fn float8() -> PrimitiveType {
    of(
        "float8",
        Domain::Float { bits: 64 },
        Storage::Float { bytes: 8 },
    )
}

pub fn text() -> PrimitiveType {
    of("text", Domain::text(), Storage::Utf8)
}

/// `varchar(n)` or `char(n)`.
pub fn characters(name: &str, length: Option<u32>) -> PrimitiveType {
    let name = match length {
        Some(n) => format!("{name}({n})"),
        None => name.to_string(),
    };
    let domain = Domain::Text { max_chars: length };
    of(&name, domain, Storage::Utf8).widening_to(&text())
}

pub fn bytea() -> PrimitiveType {
    of("bytea", Domain::bytes(), Storage::Bytes)
}

pub fn date() -> PrimitiveType {
    of("date", Domain::Date, Storage::Days)
}

pub fn timestamp(zoned: bool) -> PrimitiveType {
    let name = if zoned { "timestamptz" } else { "timestamp" };
    let domain = Domain::Timestamp { zoned, digits: 6 };
    of(name, domain, Storage::Instant)
}

/// A type only Postgres reads: its values are their texts.
pub fn opaque(name: &str) -> PrimitiveType {
    of(name, Domain::Opaque(name.into()), Storage::Utf8)
}

pub fn enumeration(name: &str, labels: Vec<String>) -> PrimitiveType {
    let labels: Vec<std::sync::Arc<str>> = labels.into_iter().map(Into::into).collect();
    of(name, Domain::OneOf(labels.into()), Storage::Utf8)
}

/// The types of no database: enums and the like are of one.
pub fn built_in() -> Vec<PrimitiveType> {
    let mut types = vec![
        int2(),
        int4(),
        int8(),
        numeric(None),
        float4(),
        float8(),
        text(),
        characters("varchar", None),
        bytea(),
        date(),
        timestamp(false),
        timestamp(true),
    ];
    types.extend(["time", "interval", "uuid", "inet"].map(opaque));
    types
}

/// `numeric(10,2)`, `varchar(5)`, `char(3)`.
pub fn named(text: &str) -> Option<PrimitiveType> {
    let (name, rest) = text.split_once('(')?;
    let numbers: Vec<u32> = rest
        .strip_suffix(')')?
        .split(',')
        .map(|n| n.trim().parse().ok())
        .collect::<Option<_>>()?;
    match (name, numbers.as_slice()) {
        ("numeric", [precision, scale]) => {
            let held = *precision <= 38 && scale <= precision;
            held.then(|| numeric(Some((*precision, *scale))))
        }
        ("varchar" | "char", [length]) => Some(characters(name, Some(*length))),
        _ => None,
    }
}
