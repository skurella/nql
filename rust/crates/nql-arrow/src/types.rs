//! Arrow's types as NQL's.

use arrow_schema::{DataType, Field, Schema, TimeUnit};
use nql::package::prelude::*;
use nql::package::{list, optional, primitive};

/// The field metadata that names an extension type, and JSON's name.
pub(crate) const EXTENSION_NAME: &str = "ARROW:extension:name";
pub(crate) const JSON_EXTENSION: &str = "arrow.json";

fn own(name: &str, domain: Domain, storage: Storage) -> PrimitiveType {
    PrimitiveType::of_package("arrow", name, domain, storage)
}

fn integer(name: &str, min: i128, max: i128, storage: Storage) -> PrimitiveType {
    own(name, Domain::Integer { min, max }, storage)
}

fn int64() -> PrimitiveType {
    integer(
        "int64",
        i64::MIN.into(),
        i64::MAX.into(),
        Storage::Int { bytes: 8 },
    )
}

fn uint64() -> PrimitiveType {
    integer("uint64", 0, u64::MAX.into(), Storage::UInt { bytes: 8 })
}

/// The decimal that sums of the others are done in.
fn unbounded_decimal() -> PrimitiveType {
    own("decimal", Domain::decimal(), Storage::Decimal { bytes: 16 })
}

/// `decimal(p,s)` held in `bytes`. A negative scale holds whole numbers.
pub(crate) fn decimal(precision: u8, scale: i8, bytes: u8) -> PrimitiveType {
    let digits = u32::from(precision) + u32::from(scale.min(0).unsigned_abs());
    let scale_digits = u32::try_from(scale).unwrap_or(0);
    // A scale that `Decimal` cannot have leaves the type unbounded.
    let fits = scale_digits <= 38;
    own(
        &format!("decimal({precision},{scale})"),
        Domain::Decimal {
            precision: fits.then_some(digits),
            scale: fits.then_some(scale_digits),
        },
        Storage::Decimal { bytes },
    )
    .widening_to(&unbounded_decimal())
}

fn timestamp(unit: TimeUnit, zoned: bool) -> PrimitiveType {
    let (unit, digits) = match unit {
        TimeUnit::Second => ("s", 0),
        TimeUnit::Millisecond => ("ms", 3),
        TimeUnit::Microsecond => ("us", 6),
        TimeUnit::Nanosecond => ("ns", 9),
    };
    let zone = if zoned { ",UTC" } else { "" };
    own(
        &format!("timestamp({unit}{zone})"),
        Domain::Timestamp { zoned, digits },
        Storage::Instant,
    )
}

fn fixed_binary(size: u32) -> PrimitiveType {
    own(
        &format!("fixed_binary({size})"),
        Domain::Bytes {
            max_len: Some(size),
        },
        Storage::FixedBytes(size),
    )
}

/// A type whose values are their text.
fn opaque(name: &str) -> PrimitiveType {
    own(
        name,
        Domain::Opaque(format!("arrow.{name}").into()),
        Storage::Utf8,
    )
}

/// The types with no parameters, and every unit of `timestamp`.
pub(crate) fn declared() -> Vec<PrimitiveType> {
    let mut types = vec![int64()];
    for (name, bytes) in [("int8", 1u8), ("int16", 2), ("int32", 4)] {
        let max = (1i128 << (8 * bytes - 1)) - 1;
        types.push(integer(name, -max - 1, max, Storage::Int { bytes }).widening_to(&int64()));
    }
    types.push(uint64());
    for (name, bytes) in [("uint8", 1u8), ("uint16", 2), ("uint32", 4)] {
        let max = (1i128 << (8 * bytes)) - 1;
        types.push(integer(name, 0, max, Storage::UInt { bytes }).widening_to(&uint64()));
    }
    for (name, bits) in [("float32", 32), ("float64", 64)] {
        let storage = Storage::Float { bytes: bits / 8 };
        types.push(own(name, Domain::Float { bits }, storage));
    }
    types.push(unbounded_decimal());
    types.push(own("utf8", Domain::text(), Storage::Utf8));
    types.push(own("binary", Domain::bytes(), Storage::Bytes));
    types.push(own("date", Domain::Date, Storage::Days));
    for unit in [
        TimeUnit::Second,
        TimeUnit::Millisecond,
        TimeUnit::Microsecond,
        TimeUnit::Nanosecond,
    ] {
        types.push(timestamp(unit, false));
        types.push(timestamp(unit, true));
    }
    types.extend(["time", "duration", "interval"].map(opaque));
    types
}

fn named(name: &str) -> PrimitiveType {
    declared()
        .into_iter()
        .find(|t| t.name() == name)
        .expect("a declared type")
}

/// `decimal(10,2)`, `decimal(10)`, `fixed_binary(16)`, or a declared name.
pub(crate) fn parse(text: &str) -> Option<PrimitiveType> {
    let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let arguments = |name: &str| compact.strip_prefix(name)?.strip_suffix(')');
    if let Some(arguments) = arguments("decimal(") {
        let (precision, scale) = arguments.split_once(',').unwrap_or((arguments, "0"));
        let precision: u8 = precision.parse().ok()?;
        let scale: i8 = scale.parse().ok()?;
        let in_range = (1..=76).contains(&precision);
        if !in_range {
            return None;
        }
        let bytes = if precision <= 38 { 16 } else { 32 };
        return (i16::from(scale) <= i16::from(precision))
            .then(|| decimal(precision, scale, bytes));
    }
    if let Some(size) = arguments("fixed_binary(") {
        return size.parse().ok().map(fixed_binary);
    }
    declared().into_iter().find(|t| t.name() == compact)
}

/// The primitive an Arrow scalar type is; None for a nested type, and for one
/// that has no primitive here.
fn scalar(data_type: &DataType) -> Option<PrimitiveType> {
    use DataType as D;
    Some(match data_type {
        D::Boolean => PrimitiveType::bool(),
        D::Int8 => named("int8"),
        D::Int16 => named("int16"),
        D::Int32 => named("int32"),
        D::Int64 => named("int64"),
        D::UInt8 => named("uint8"),
        D::UInt16 => named("uint16"),
        D::UInt32 => named("uint32"),
        D::UInt64 => named("uint64"),
        D::Float16 | D::Float32 => named("float32"),
        D::Float64 => named("float64"),
        D::Decimal32(p, s) => decimal(*p, *s, 4),
        D::Decimal64(p, s) => decimal(*p, *s, 8),
        D::Decimal128(p, s) => decimal(*p, *s, 16),
        D::Decimal256(p, s) => decimal(*p, *s, 32),
        D::Utf8 | D::LargeUtf8 | D::Utf8View => named("utf8"),
        D::Binary | D::LargeBinary | D::BinaryView => named("binary"),
        D::FixedSizeBinary(size) => fixed_binary(u32::try_from(*size).unwrap_or(0)),
        D::Date32 | D::Date64 => named("date"),
        D::Timestamp(unit, zone) => timestamp(*unit, zone.is_some()),
        D::Time32(_) | D::Time64(_) => named("time"),
        D::Duration(_) => named("duration"),
        D::Interval(_) => named("interval"),
        _ => return None,
    })
}

/// Whether a field's text is JSON, by its extension type.
pub(crate) fn is_json(field: &Field) -> bool {
    let text = matches!(
        field.data_type(),
        DataType::Utf8 | DataType::LargeUtf8 | DataType::Utf8View
    );
    let named = field.metadata().get(EXTENSION_NAME);
    text && named.is_some_and(|name| name == JSON_EXTENSION)
}

/// The NQL type of an Arrow field: optional where it is nullable.
pub(crate) fn field_type(field: &Field) -> NqlType {
    let dynamic = || primitive(&PrimitiveType::new("dynamic"));
    // JSON has a null of its own, whatever the field says.
    if is_json(field) || *field.data_type() == DataType::Null {
        return optional(dynamic());
    }
    let mut ty = data_type_type(field.data_type());
    ty.optional = field.is_nullable();
    ty
}

/// The non-optional NQL type of an Arrow data type.
fn data_type_type(data_type: &DataType) -> NqlType {
    use DataType as D;
    match data_type {
        D::Dictionary(_, value) => data_type_type(value),
        D::List(item)
        | D::LargeList(item)
        | D::ListView(item)
        | D::LargeListView(item)
        | D::FixedSizeList(item, _) => list(field_type(item)),
        // The entries are a struct of the key and the value.
        D::Map(entries, _) => list(field_type(entries)),
        D::Struct(fields) => NqlType::structure(
            fields
                .iter()
                .map(|f| FieldDef::new(f.name(), field_type(f)))
                .collect(),
            false,
        ),
        D::Null => optional(primitive(&PrimitiveType::new("dynamic"))),
        // Its values are errors, so that the other columns can still be read.
        other => match scalar(other) {
            Some(ty) => primitive(&ty),
            None => primitive(&opaque("unsupported")),
        },
    }
}

pub(crate) fn fields_of(schema: &Schema) -> Vec<FieldDef> {
    schema
        .fields()
        .iter()
        .map(|f| FieldDef::new(f.name(), field_type(f)))
        .collect()
}

/// The type of a schema's rows: a struct of its columns.
pub fn type_of(schema: &Schema) -> NqlType {
    NqlType::structure(fields_of(schema), false)
}
