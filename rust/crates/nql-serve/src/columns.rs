//! The columns a result of a type has, and its values as rows of them.

use nql::types::domain::Domain;
use nql::types::element::Kind;
use nql::types::ty::NqlType;
use nql::types::value::Value;

/// The Postgres types a column is of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PgType {
    Bool,
    Int2,
    Int4,
    Int8,
    Float4,
    Float8,
    Numeric,
    Text,
    Varchar,
    Bytea,
    Date,
    Timestamp,
    Timestamptz,
    Jsonb,
}

impl PgType {
    pub fn oid(self) -> i32 {
        match self {
            PgType::Bool => 16,
            PgType::Bytea => 17,
            PgType::Int8 => 20,
            PgType::Int2 => 21,
            PgType::Int4 => 23,
            PgType::Text => 25,
            PgType::Float4 => 700,
            PgType::Float8 => 701,
            PgType::Varchar => 1043,
            PgType::Date => 1082,
            PgType::Timestamp => 1114,
            PgType::Timestamptz => 1184,
            PgType::Numeric => 1700,
            PgType::Jsonb => 3802,
        }
    }

    /// The bytes of a value; -1: it varies.
    pub fn size(self) -> i16 {
        match self {
            PgType::Bool => 1,
            PgType::Int2 => 2,
            PgType::Int4 | PgType::Float4 | PgType::Date => 4,
            PgType::Int8 | PgType::Float8 | PgType::Timestamp | PgType::Timestamptz => 8,
            _ => -1,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Column {
    pub name: String,
    pub ty: NqlType,
    pub pg: PgType,
    /// The type's modifier, `numeric`'s precision and scale; -1: none.
    pub modifier: i32,
}

impl Column {
    pub fn new(name: &str, ty: &NqlType) -> Column {
        let (pg, modifier) = pg_type(ty);
        Column {
            name: name.to_string(),
            ty: ty.clone(),
            pg,
            modifier,
        }
    }
}

fn pg_type(ty: &NqlType) -> (PgType, i32) {
    let Kind::Primitive(primitive) = &ty.kind else {
        return (PgType::Jsonb, -1);
    };
    let pg = match primitive.domain() {
        Domain::Bool => PgType::Bool,
        Domain::Dynamic => PgType::Jsonb,
        Domain::Integer { min, max } => {
            let within = |low: i64, high: i64| *min >= low.into() && *max <= high.into();
            if within(i16::MIN.into(), i16::MAX.into()) {
                PgType::Int2
            } else if within(i32::MIN.into(), i32::MAX.into()) {
                PgType::Int4
            } else if within(i64::MIN, i64::MAX) {
                PgType::Int8
            } else {
                PgType::Numeric
            }
        }
        Domain::Decimal { precision, scale } => {
            let modifier = match (precision, scale) {
                (Some(p), Some(s)) => ((*p << 16) | *s) as i32 + 4,
                _ => -1,
            };
            return (PgType::Numeric, modifier);
        }
        Domain::Float { bits: 32 } => PgType::Float4,
        Domain::Float { .. } => PgType::Float8,
        Domain::Text { max_chars: Some(n) } => return (PgType::Varchar, *n as i32 + 4),
        Domain::Bytes { .. } => PgType::Bytea,
        Domain::Date => PgType::Date,
        Domain::Timestamp { zoned: true, .. } => PgType::Timestamptz,
        Domain::Timestamp { zoned: false, .. } => PgType::Timestamp,
        Domain::Text { max_chars: None } | Domain::Type | Domain::OneOf(_) | Domain::Opaque(_) => {
            PgType::Text
        }
    };
    (pg, -1)
}

/// How a result's values become rows.
#[derive(Clone, Copy, Debug)]
enum Rows {
    /// Each row is a struct, a column per field.
    Structs,
    /// Each row is the one column's value.
    Values,
    /// A `dynamic` result: a list's elements are its rows.
    Dynamic,
}

/// The columns of a result and how to take a row apart.
#[derive(Clone, Debug)]
pub struct Shape {
    pub columns: Vec<Column>,
    rows: Rows,
}

impl Shape {
    pub fn new(columns: Vec<Column>) -> Shape {
        Shape {
            columns,
            rows: Rows::Structs,
        }
    }

    /// The shape of a query's result of type `ty`.
    pub fn of(ty: &NqlType) -> Shape {
        let row = match &ty.kind {
            Kind::List(list) => &*list.item,
            _ => ty,
        };
        if let Kind::Struct(record) = &row.kind {
            let columns = record
                .fields
                .iter()
                .map(|field| Column::new(&field.name, &field.ty))
                .collect();
            return Shape::new(columns);
        }
        let dynamic = row
            .kind
            .as_primitive()
            .is_some_and(|p| *p.domain() == Domain::Dynamic);
        let whole = !matches!(ty.kind, Kind::List(_));
        Shape {
            columns: vec![Column::new("value", row)],
            rows: if dynamic && whole {
                Rows::Dynamic
            } else {
                Rows::Values
            },
        }
    }

    /// The rows that one row of a batch makes.
    pub fn split(&self, row: Value) -> Vec<Value> {
        match (self.rows, row) {
            (Rows::Dynamic, Value::List(items)) => items,
            (_, row) => vec![row],
        }
    }

    /// The columns' values in `row`.
    pub fn cells<'a>(&self, row: &'a Value) -> Vec<&'a Value> {
        match (self.rows, row) {
            (Rows::Structs, Value::Struct(values)) => values.iter().collect(),
            (Rows::Structs, _) => self.columns.iter().map(|_| &Value::Null).collect(),
            _ => vec![row],
        }
    }
}
