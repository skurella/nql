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
    let ty = of(name, Domain::Opaque(name.into()), Storage::Utf8);
    match name {
        "uuid" => ty.with_canonical(uuid),
        "inet" => ty.with_canonical(inet),
        _ => ty,
    }
}

/// A uuid as Postgres writes one: 32 hex digits in lower case, hyphenated.
/// It reads them in either case, with a hyphen after any four, in braces.
fn uuid(text: &str) -> Option<String> {
    let inner = match text.strip_prefix('{') {
        Some(rest) => rest.strip_suffix('}')?,
        None => text,
    };
    let mut digits = String::with_capacity(32);
    for (index, part) in inner.split('-').enumerate() {
        let empty = part.is_empty();
        if empty || (index > 0 && !digits.len().is_multiple_of(4)) {
            return None;
        }
        digits.push_str(&part.to_ascii_lowercase());
    }
    let hex = digits.len() == 32 && digits.bytes().all(|b| b.is_ascii_hexdigit());
    hex.then(|| {
        let parts = [0..8, 8..12, 12..16, 16..20, 20..32].map(|range| &digits[range]);
        parts.join("-")
    })
}

/// An address as Postgres writes an `inet`: with the length of its network
/// unless that is the whole address.
fn inet(text: &str) -> Option<String> {
    let (address, bits) = match text.split_once('/') {
        Some((address, bits)) => (address, Some(bits.parse::<u8>().ok()?)),
        None => (text, None),
    };
    let address: std::net::IpAddr = address.parse().ok()?;
    let whole = if address.is_ipv4() { 32 } else { 128 };
    match bits {
        Some(bits) if bits > whole => None,
        Some(bits) if bits < whole => Some(format!("{address}/{bits}")),
        _ => Some(address.to_string()),
    }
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

#[cfg(test)]
mod tests {
    use super::{inet, uuid};

    #[test]
    fn a_uuid_has_one_form() {
        let one = "a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11";
        for written in [
            one,
            "A0EEBC99-9C0B-4EF8-BB6D-6BB9BD380A11",
            "{a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11}",
            "a0eebc999c0b4ef8bb6d6bb9bd380a11",
        ] {
            assert_eq!(uuid(written).as_deref(), Some(one), "{written}");
        }
        for written in [
            "garbage",
            "",
            "a0eebc99",
            "a0e-ebc999c0b4ef8bb6d6bb9bd380a11",
        ] {
            assert_eq!(uuid(written), None, "{written}");
        }
    }

    #[test]
    fn an_address_has_one_form() {
        assert_eq!(inet("10.0.0.1/32").as_deref(), Some("10.0.0.1"));
        assert_eq!(inet("10.0.0.0/8").as_deref(), Some("10.0.0.0/8"));
        assert_eq!(inet("2001:DB8:0::1").as_deref(), Some("2001:db8::1"));
        assert_eq!(inet("10.0.0.1/33"), None);
        assert_eq!(inet("example.com"), None);
    }
}
