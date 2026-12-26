//! The types of SQLite's columns, by their declared types.

use nql::package::prelude::*;

/// A column's type. SQLite has five kinds of values and lets a column declare
/// any name; dates and booleans are held as SQLite holds them, as ISO text
/// and as 0 or 1, so that nothing is guessed about how a file encodes them.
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
            ColumnType::Date => ("date", Domain::text(), Storage::Utf8),
            ColumnType::Datetime => ("datetime", Domain::text(), Storage::Utf8),
            ColumnType::Boolean => (
                "boolean",
                Domain::Integer { min: 0, max: 1 },
                Storage::Int { bytes: 1 },
            ),
            ColumnType::Any => ("any", Domain::Dynamic, Storage::Dynamic),
        };
        PrimitiveType::of_package("sqlite", name, domain, storage)
    }
}

pub fn all() -> Vec<PrimitiveType> {
    ColumnType::ALL.iter().map(|t| t.primitive()).collect()
}
