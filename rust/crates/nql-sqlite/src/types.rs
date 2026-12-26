//! The types of SQLite's columns, by their declared types.

use nql::package::prelude::*;

/// A column's type. SQLite has five kinds of values and lets a column declare
/// any name. A boolean is 0 or 1, and a date or datetime is ISO text; any
/// other value in such a column is an error value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColumnType {
    Integer,
    Real,
    Text,
    Blob,
    Numeric,
    Date,
    Datetime,
    Boolean,
    /// `TIME`: the text of a time, which NQL has no type for.
    Time,
    /// Text in a column of a name such as `UUID` or `STRING`, which SQLite
    /// does not know for a text's: it stores a number there as a number.
    Label,
    /// JSON text, read as `dynamic`.
    Json,
    /// `ANY`, no declared type, or a name of no known meaning: each value
    /// says what it is.
    Any,
}

impl ColumnType {
    pub const ALL: [ColumnType; 12] = [
        ColumnType::Integer,
        ColumnType::Real,
        ColumnType::Text,
        ColumnType::Blob,
        ColumnType::Numeric,
        ColumnType::Date,
        ColumnType::Datetime,
        ColumnType::Boolean,
        ColumnType::Time,
        ColumnType::Label,
        ColumnType::Json,
        ColumnType::Any,
    ];

    /// What the type is called, without its package.
    pub fn key(self) -> &'static str {
        match self {
            ColumnType::Integer => "integer",
            ColumnType::Real => "real",
            ColumnType::Text => "text",
            ColumnType::Blob => "blob",
            ColumnType::Numeric => "numeric",
            ColumnType::Date => "date",
            ColumnType::Datetime => "datetime",
            ColumnType::Boolean => "boolean",
            ColumnType::Time => "time",
            ColumnType::Label => "label",
            ColumnType::Json => "json",
            ColumnType::Any => "any",
        }
    }

    /// The type of a declared type, without its `(…)`: by the whole name
    /// where it is a common one, else by SQLite's affinity rules, but that a
    /// name of numeric affinity is a number only where it says so.
    pub fn of_declared(declared: &str) -> ColumnType {
        let name = base_name(declared);
        let has = |parts: &[&str]| parts.iter().any(|p| name.contains(p));
        let first = name.split(' ').next().unwrap_or_default();
        match first {
            "" | "ANY" => ColumnType::Any,
            "BOOL" | "BOOLEAN" => ColumnType::Boolean,
            "DATE" => ColumnType::Date,
            "DATETIME" | "TIMESTAMP" | "TIMESTAMPTZ" => ColumnType::Datetime,
            "TIME" | "TIMETZ" => ColumnType::Time,
            "JSON" | "JSONB" => ColumnType::Json,
            "UUID" | "STRING" | "ENUM" => ColumnType::Label,
            _ if has(&["INT"]) => ColumnType::Integer,
            _ if has(&["CHAR", "CLOB", "TEXT"]) => ColumnType::Text,
            _ if has(&["BLOB"]) => ColumnType::Blob,
            _ if has(&["REAL", "FLOA", "DOUB"]) => ColumnType::Real,
            "NUMERIC" | "DECIMAL" | "DEC" | "NUMBER" => ColumnType::Numeric,
            _ => ColumnType::Any,
        }
    }

    pub fn primitive(self) -> PrimitiveType {
        let (name, domain, storage) = match self {
            ColumnType::Integer => ("integer", Domain::int64(), Storage::Int { bytes: 8 }),
            ColumnType::Real => (
                "real",
                Domain::Float { bits: 64 },
                Storage::Float { bytes: 8 },
            ),
            ColumnType::Text => ("text", Domain::text(), Storage::Utf8),
            ColumnType::Blob => ("blob", Domain::bytes(), Storage::Bytes),
            ColumnType::Numeric => ("numeric", Domain::decimal(), Storage::Decimal { bytes: 16 }),
            ColumnType::Date => ("date", Domain::Date, Storage::Days),
            // No zone: a `Z` or an offset in the text is taken to UTC.
            ColumnType::Datetime => (
                "datetime",
                Domain::Timestamp {
                    zoned: false,
                    digits: 9,
                },
                Storage::Instant,
            ),
            ColumnType::Time => ("time", Domain::text(), Storage::Utf8),
            ColumnType::Label => return ColumnType::Text.primitive(),
            // The standard type, as Postgres's `jsonb` is.
            ColumnType::Json => return PrimitiveType::new("dynamic"),
            // The standard type, as Postgres's `bool` is.
            ColumnType::Boolean => return PrimitiveType::bool(),
            ColumnType::Any => ("any", Domain::Dynamic, Storage::Dynamic),
        };
        PrimitiveType::of_package("sqlite", name, domain, storage)
    }
}

pub fn all() -> Vec<PrimitiveType> {
    let own = ColumnType::ALL.iter().map(|t| t.primitive());
    let mut types: Vec<PrimitiveType> = own.filter(|t| t.package().is_some()).collect();
    types.dedup();
    types
}

/// A declared type in capitals, without what is in brackets.
fn base_name(declared: &str) -> String {
    let mut depth = 0;
    let outside = declared.chars().filter(|c| {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => return depth == 0,
        }
        false
    });
    let name: String = outside.collect::<String>().to_ascii_uppercase();
    name.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The scale a `NUMERIC(p,s)` declares, or 0 for `NUMERIC(p)`.
pub fn declared_scale(declared: &str) -> Option<u32> {
    let (_, rest) = declared.split_once('(')?;
    let numbers = rest.split_once(')')?.0;
    let scale = match numbers.split_once(',') {
        Some((_, scale)) => scale.trim().parse().ok()?,
        None => 0,
    };
    (scale <= 38).then_some(scale)
}

/// `numeric` showing `scale` digits after the point; its domain is as wide.
pub fn scaled_numeric(precision: &str, scale: u32) -> PrimitiveType {
    let name = format!("numeric({precision},{scale})");
    let storage = Storage::Decimal { bytes: 16 };
    PrimitiveType::of_package("sqlite", &name, Domain::decimal(), storage)
        .widening_to(&ColumnType::Numeric.primitive())
}

/// `numeric(p,s)`, as a column declared so is read.
pub fn named(text: &str) -> Option<PrimitiveType> {
    let numbers = text.strip_prefix("numeric(")?.strip_suffix(')')?;
    let (precision, scale) = numbers.split_once(',')?;
    let (precision, scale) = (precision.trim(), scale.trim().parse().ok()?);
    let precision: u32 = precision.parse().ok()?;
    (scale <= 38).then(|| scaled_numeric(&precision.to_string(), scale))
}

/// The precision of a `NUMERIC(p,…)`, as written.
pub fn declared_precision(declared: &str) -> Option<&str> {
    let (_, rest) = declared.split_once('(')?;
    let numbers = rest.split_once(')')?.0;
    Some(numbers.split(',').next()?.trim())
}
