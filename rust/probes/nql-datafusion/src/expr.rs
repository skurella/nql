//! A `RowExpr` as a DataFusion `Expr` with NQL's meaning.

use datafusion::arrow::datatypes::{DataType, Schema, TimeUnit};
use datafusion::functions::expr_fn::{contains, isnan, starts_with};
use datafusion::logical_expr::{lit, not, when, Expr};
use datafusion::prelude::ident;
use datafusion::scalar::ScalarValue;
use nql::package::RowExpr;
use nql::types::value::Value;

/// What a column's values compare as.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Kind {
    Bool,
    /// An integer of at most this magnitude.
    Int(u64),
    Float,
    Decimal(u8, i8),
    Text,
    Date,
    Timestamp,
}

/// None for a type whose values NQL compares in another way, or may be errors.
pub(crate) fn kind_of(data_type: &DataType) -> Option<Kind> {
    use DataType as D;
    Some(match data_type {
        D::Boolean => Kind::Bool,
        D::Int8 => Kind::Int(1 << 7),
        D::Int16 => Kind::Int(1 << 15),
        D::Int32 => Kind::Int(1 << 31),
        D::Int64 => Kind::Int(1 << 63),
        D::UInt8 => Kind::Int(u8::MAX.into()),
        D::UInt16 => Kind::Int(u16::MAX.into()),
        D::UInt32 => Kind::Int(u32::MAX.into()),
        D::UInt64 => Kind::Int(u64::MAX),
        D::Float16 | D::Float32 | D::Float64 => Kind::Float,
        D::Decimal32(p, s) | D::Decimal64(p, s) | D::Decimal128(p, s) if *s >= 0 => {
            Kind::Decimal(*p, *s)
        }
        D::Utf8 | D::LargeUtf8 | D::Utf8View => Kind::Text,
        D::Date32 => Kind::Date,
        D::Timestamp(..) => Kind::Timestamp,
        _ => return None,
    })
}

pub(crate) struct Compiled {
    pub(crate) expr: Expr,
    pub(crate) kind: Kind,
}

pub(crate) fn column(schema: &Schema, name: &str) -> Option<Compiled> {
    let field = schema.field_with_name(name).ok()?;
    Some(Compiled {
        expr: ident(name),
        kind: kind_of(field.data_type())?,
    })
}

/// `value` for a comparison with a column of `data_type`: in that type where it
/// is exactly one of its values, so that statistics can prune.
pub(crate) fn literal(value: &Value, data_type: &DataType) -> Option<ScalarValue> {
    let kind = kind_of(data_type)?;
    let natural = match (kind, value) {
        (Kind::Bool, Value::Bool(b)) => ScalarValue::Boolean(Some(*b)),
        (Kind::Int(_), Value::Int(n)) => ScalarValue::Int64(Some(*n)),
        (Kind::Int(_), Value::Decimal(d)) => ScalarValue::Decimal128(Some(d.to_i128()?), 38, 0),
        (Kind::Float, Value::Float(x)) => ScalarValue::Float64(Some(*x)),
        (Kind::Float, Value::Int(n)) => ScalarValue::Float64(Some(*n as f64)),
        (Kind::Decimal(..), Value::Int(n)) => ScalarValue::Decimal128(Some((*n).into()), 38, 0),
        (Kind::Decimal(..), Value::Decimal(d)) => {
            ScalarValue::Decimal128(Some(d.coefficient()), 38, d.scale() as i8)
        }
        (Kind::Text, Value::Text(t)) => ScalarValue::Utf8(Some(t.to_string())),
        (Kind::Date, Value::Date(d)) => ScalarValue::Date32(Some(*d)),
        (Kind::Timestamp, Value::Timestamp(t)) => {
            let DataType::Timestamp(unit, zone) = data_type else {
                return None;
            };
            let per: i64 = match unit {
                TimeUnit::Second => 1,
                TimeUnit::Millisecond => 1_000,
                TimeUnit::Microsecond => 1_000_000,
                TimeUnit::Nanosecond => 1_000_000_000,
            };
            let step = 1_000_000_000 / per as u32;
            if t.nanos % step != 0 {
                return None;
            }
            let n = t
                .secs
                .checked_mul(per)?
                .checked_add(i64::from(t.nanos / step))?;
            let zone = zone.clone();
            return Some(match unit {
                TimeUnit::Second => ScalarValue::TimestampSecond(Some(n), zone),
                TimeUnit::Millisecond => ScalarValue::TimestampMillisecond(Some(n), zone),
                TimeUnit::Microsecond => ScalarValue::TimestampMicrosecond(Some(n), zone),
                TimeUnit::Nanosecond => ScalarValue::TimestampNanosecond(Some(n), zone),
            });
        }
        _ => return None,
    };
    let exact = natural
        .cast_to(data_type)
        .ok()
        .filter(|cast| cast.cast_to(&natural.data_type()).ok().as_ref() == Some(&natural));
    Some(exact.unwrap_or(natural))
}

/// A float as NQL orders and compares it: one NaN, and no -0.0.
pub(crate) fn normal(float: Expr) -> Expr {
    when(isnan(float.clone()), lit(f64::NAN))
        .otherwise(float + lit(0.0_f64))
        .expect("a case")
}

fn operator(name: &str, a: Expr, b: Expr) -> Expr {
    match name {
        "=" => a.eq(b),
        "!=" => a.not_eq(b),
        "<" => a.lt(b),
        "<=" => a.lt_eq(b),
        ">" => a.gt(b),
        ">=" => a.gt_eq(b),
        other => unreachable!("{other} is not a comparison"),
    }
}

/// A float column against a literal, in a form that row group statistics still
/// prune. Arrow orders floats totally (NaN is above all and equals itself, and
/// -0.0 is below 0.0); NQL's operators are IEEE's.
fn float_with_literal(name: &str, column: Expr, x: f64) -> Option<Expr> {
    if x.is_nan() {
        return None;
    }
    let zero = |z: f64| lit(z);
    let compared = if x == 0.0 {
        let c = column.clone();
        match name {
            "=" => c.clone().eq(zero(0.0)).or(c.eq(zero(-0.0))),
            "!=" => c.clone().not_eq(zero(0.0)).and(c.not_eq(zero(-0.0))),
            "<" => c.lt(zero(-0.0)),
            "<=" => c.lt_eq(zero(0.0)),
            ">" => c.gt(zero(0.0)),
            _ => c.gt_eq(zero(-0.0)),
        }
    } else {
        operator(name, column.clone(), lit(x))
    };
    Some(match name {
        // NaN differs from everything. `isnan` also keeps statistics, which
        // leave NaN out, from dropping a group.
        "!=" => compared.or(isnan(column)),
        // Arrow has NaN above everything, or, with its sign set, below.
        _ => compared.and(not(isnan(column))),
    })
}

fn comparison(name: &str, left: &RowExpr, right: &RowExpr, schema: &Schema) -> Option<Expr> {
    let flipped = |name| match name {
        "<" => ">",
        "<=" => ">=",
        ">" => "<",
        ">=" => "<=",
        other => other,
    };
    match (left, right) {
        (RowExpr::Literal(..), RowExpr::Literal(..)) => None,
        (RowExpr::Literal(..), _) => comparison(flipped(name), right, left, schema),
        (RowExpr::Field(field, _), RowExpr::Literal(value, _)) => {
            let data_type = schema.field_with_name(field).ok()?.data_type();
            let column = column(schema, field)?;
            let ordered = !matches!(column.kind, Kind::Bool) || matches!(name, "=" | "!=");
            if !ordered {
                return None;
            }
            let value = literal(value, data_type)?;
            match (column.kind, &value) {
                (Kind::Float, _) => {
                    let ScalarValue::Float64(Some(x)) = value.cast_to(&DataType::Float64).ok()?
                    else {
                        return None;
                    };
                    float_with_literal(name, column.expr, x)
                }
                _ => Some(operator(name, column.expr, lit(value))),
            }
        }
        _ => {
            let (a, b) = (compile(left, schema)?, compile(right, schema)?);
            let alike = match (a.kind, b.kind) {
                (Kind::Int(_) | Kind::Decimal(..), Kind::Int(_) | Kind::Decimal(..)) => true,
                (a, b) => a == b,
            };
            if !alike {
                return None;
            }
            if a.kind != Kind::Float {
                return Some(operator(name, a.expr, b.expr));
            }
            let either_nan = isnan(a.expr.clone()).or(isnan(b.expr.clone()));
            let null = a.expr.clone().is_null().or(b.expr.clone().is_null());
            let compared = operator(name, a.expr + lit(0.0_f64), b.expr + lit(0.0_f64));
            when(null, lit(ScalarValue::Boolean(None)))
                .when(either_nan, lit(name == "!="))
                .otherwise(compared)
                .ok()
        }
    }
}

/// None where the expression is not one DataFusion is given.
pub(crate) fn compile(expression: &RowExpr, schema: &Schema) -> Option<Compiled> {
    let boolean = |expr| {
        Some(Compiled {
            expr,
            kind: Kind::Bool,
        })
    };
    match expression {
        RowExpr::Field(name, _) => column(schema, name),
        RowExpr::Literal(..) => None,
        RowExpr::Call(name, arguments, _) => {
            let of = |argument: &RowExpr, kind: Kind| match argument {
                RowExpr::Literal(value, _) => {
                    let data_type = match kind {
                        Kind::Bool => DataType::Boolean,
                        Kind::Text => DataType::Utf8,
                        _ => return None,
                    };
                    literal(value, &data_type).map(lit)
                }
                other => {
                    let compiled = compile(other, schema)?;
                    (compiled.kind == kind).then_some(compiled.expr)
                }
            };
            match (&**name, arguments.as_slice()) {
                ("=" | "!=" | "<" | "<=" | ">" | ">=", [a, b]) => {
                    boolean(comparison(name, a, b, schema)?)
                }
                // SQL's three-valued logic is NQL's.
                ("and", [a, b]) => boolean(of(a, Kind::Bool)?.and(of(b, Kind::Bool)?)),
                ("or", [a, b]) => boolean(of(a, Kind::Bool)?.or(of(b, Kind::Bool)?)),
                ("not", [a]) => boolean(not(of(a, Kind::Bool)?)),
                ("has_value", [RowExpr::Field(field, _)]) => {
                    schema.field_with_name(field).ok()?;
                    boolean(ident(field).is_not_null())
                }
                ("starts_with", [a, b]) => {
                    boolean(starts_with(of(a, Kind::Text)?, of(b, Kind::Text)?))
                }
                ("contains", [a, b]) => boolean(contains(of(a, Kind::Text)?, of(b, Kind::Text)?)),
                _ => None,
            }
        }
    }
}
