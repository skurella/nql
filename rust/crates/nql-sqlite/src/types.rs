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
    /// `ANY`, or no declared type: each value says what it is.
    Any,
}

impl ColumnType {
    pub const ALL: [ColumnType; 9] = [
        ColumnType::Integer,
        ColumnType::Real,
        ColumnType::Text,
        ColumnType::Blob,
        ColumnType::Numeric,
        ColumnType::Date,
        ColumnType::Datetime,
        ColumnType::Boolean,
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
            ColumnType::Any => "any",
        }
    }

    /// By the whole declared name where it is a common one, else by SQLite's
    /// affinity rules.
    pub fn of_declared(declared: &str) -> ColumnType {
        let name = declared.trim().to_ascii_uppercase();
        let has = |parts: &[&str]| parts.iter().any(|p| name.contains(p));
        match name.as_str() {
            "" | "ANY" => ColumnType::Any,
            "BOOL" | "BOOLEAN" => ColumnType::Boolean,
            "DATE" => ColumnType::Date,
            "DATETIME" | "TIMESTAMP" => ColumnType::Datetime,
            _ if has(&["INT"]) => ColumnType::Integer,
            _ if has(&["CHAR", "CLOB", "TEXT"]) => ColumnType::Text,
            _ if has(&["BLOB"]) => ColumnType::Blob,
            _ if has(&["REAL", "FLOA", "DOUB"]) => ColumnType::Real,
            _ => ColumnType::Numeric,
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
            // The standard type, as Postgres's `bool` is.
            ColumnType::Boolean => return PrimitiveType::bool(),
            ColumnType::Any => ("any", Domain::Dynamic, Storage::Dynamic),
        };
        PrimitiveType::of_package("sqlite", name, domain, storage)
    }
}

pub fn all() -> Vec<PrimitiveType> {
    let own = ColumnType::ALL.iter().map(|t| t.primitive());
    own.filter(|t| t.package().is_some()).collect()
}
