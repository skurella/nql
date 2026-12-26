//! NQL values to Arrow arrays, by the domain and storage of any package's type.

use std::collections::HashMap;
use std::sync::Arc;

use arrow_array::types::*;
use arrow_array::*;
use arrow_buffer::{i256, NullBuffer, OffsetBuffer};
use arrow_schema::{DataType, Field, Fields, Schema, TimeUnit};
use nql::package::prelude::*;
use nql::package::Result;
use nql::types::decimal::Decimal;
use nql::types::time::Timestamp;
use nql::types::value::{format_float, format_literal};

use crate::decode::per_second;
use crate::types::{EXTENSION_NAME, JSON_EXTENSION};

/// The schema of rows of the type `row`: a struct's fields are the columns,
/// anything else is one column `value`. An error for a decimal with no fixed
/// scale, which is known only from values (`rows_to_batch`).
pub fn schema_of(row: &NqlType) -> Result<Schema> {
    check_type(row, "value")?;
    if let Some(column) = unscaled(row, "value") {
        return Err(PackageError(format!(
            "column '{column}': the scale of an unbounded decimal is known only from its values"
        )));
    }
    Ok(Encoder::new(row)?.encode(&[])?.schema().as_ref().clone())
}

/// Rows of the type `row` as a record batch.
pub fn rows_to_batch(row: &NqlType, rows: &[Value]) -> Result<RecordBatch> {
    Encoder::new(row)?.encode(rows)
}

/// Whether values of `ty` have a place in Arrow and Parquet.
pub(crate) fn check_type(ty: &NqlType, path: &str) -> Result<()> {
    match &ty.kind {
        Kind::Primitive(_) => Ok(()),
        Kind::List(list) => check_type(&list.item, &format!("{path}[]")),
        Kind::Struct(record) => {
            if record.fields.is_empty() {
                return Err(PackageError(format!(
                    "column '{path}' is a struct without fields, which cannot be written"
                )));
            }
            record
                .fields
                .iter()
                .try_for_each(|f| check_type(&f.ty, &format!("{path}.{}", f.name)))
        }
    }
}

/// The first column whose decimal scale its type does not give.
fn unscaled(ty: &NqlType, path: &str) -> Option<String> {
    match &ty.kind {
        Kind::Primitive(p) => matches!(p.domain(), Domain::Decimal { scale: None, .. })
            .then(|| path.to_string()),
        Kind::List(list) => unscaled(&list.item, path),
        Kind::Struct(record) => record
            .fields
            .iter()
            .find_map(|f| unscaled(&f.ty, &f.name)),
    }
}

/// Makes batches of one schema: what the first values leave open (the scale of
/// an unbounded decimal) stays as they chose it.
pub(crate) struct Encoder {
    row: NqlType,
    schema: Option<Arc<Schema>>,
}

impl Encoder {
    pub(crate) fn new(row: &NqlType) -> Result<Encoder> {
        check_type(row, "value")?;
        Ok(Encoder {
            row: row.clone(),
            schema: None,
        })
    }

    pub(crate) fn encode(&mut self, rows: &[Value]) -> Result<RecordBatch> {
        // The columns' names, types and values.
        let columns: Vec<(&str, &NqlType, Vec<&Value>)> = match &self.row.kind {
            Kind::Struct(record) if !self.row.optional => {
                let mut columns: Vec<_> = record
                    .fields
                    .iter()
                    .map(|f| (f.name.as_str(), &f.ty, Vec::with_capacity(rows.len())))
                    .collect();
                for row in rows {
                    let values = fields_of_row(row, columns.len(), "value")?;
                    for (column, value) in columns.iter_mut().zip(values) {
                        column.2.push(value);
                    }
                }
                columns
            }
            _ => vec![("value", &self.row, rows.iter().collect())],
        };
        let mut fields = Vec::with_capacity(columns.len());
        let mut arrays = Vec::with_capacity(columns.len());
        for (i, (name, ty, values)) in columns.into_iter().enumerate() {
            let chosen = self.schema.as_ref().map(|s| s.field(i).data_type());
            let array = build(ty, &values, chosen, name)?;
            fields.push(field_of(name, ty, &array));
            arrays.push(array);
        }
        let schema = self
            .schema
            .get_or_insert_with(|| Arc::new(Schema::new(fields)))
            .clone();
        let options = RecordBatchOptions::new().with_row_count(Some(rows.len()));
        RecordBatch::try_new_with_options(schema, arrays, &options)
            .map_err(|e| PackageError(format!("a value is not of its column's type: {e}")))
    }
}

/// The Arrow field of a column of `ty`. A dynamic one is JSON text.
fn field_of(name: &str, ty: &NqlType, array: &ArrayRef) -> Field {
    let dynamic = matches!(&ty.kind, Kind::Primitive(p) if *p.domain() == Domain::Dynamic);
    let field = Field::new(name, array.data_type().clone(), ty.optional || dynamic);
    if !dynamic {
        return field;
    }
    field.with_metadata(HashMap::from([(
        EXTENSION_NAME.to_string(),
        JSON_EXTENSION.to_string(),
    )]))
}

fn fields_of_row<'a>(row: &'a Value, count: usize, path: &str) -> Result<&'a [Value]> {
    match row {
        Value::Struct(values) if values.len() == count => Ok(values),
        other => Err(problem(path, other, "a struct of its fields")),
    }
}

/// Why `value` cannot be written to the column `path`.
fn problem(path: &str, value: &Value, wanted: &str) -> PackageError {
    let shown = match value {
        Value::Error(message) => {
            return PackageError(format!("column '{path}' holds an error: {message}"))
        }
        Value::Null => "null".to_string(),
        Value::Decimal(d) => d.to_string(),
        Value::Date(_) | Value::Timestamp(_) | Value::Bytes(_) => format!("{value:?}"),
        Value::Struct(_) | Value::List(_) | Value::Object(_) => format!("{value:?}"),
        other => format_literal(other),
    };
    PackageError(format!("column '{path}': {shown} is not {wanted}"))
}

/// The values converted, None for null; an error names the first that cannot.
fn convert<T>(
    values: &[&Value],
    path: &str,
    wanted: &str,
    one: impl Fn(&Value) -> Option<T>,
) -> Result<Vec<Option<T>>> {
    values
        .iter()
        .map(|&value| match value {
            Value::Null => Ok(None),
            value => one(value)
                .map(Some)
                .ok_or_else(|| problem(path, value, wanted)),
        })
        .collect()
}

fn integer(value: &Value) -> Option<i128> {
    match value {
        Value::Int(n) => Some((*n).into()),
        Value::Decimal(d) => d.to_i128(),
        _ => None,
    }
}

fn float(value: &Value) -> Option<f64> {
    match value {
        Value::Float(x) => Some(*x),
        Value::Int(n) => Some(*n as f64),
        Value::Decimal(d) => Some(d.to_f64()),
        _ => None,
    }
}

fn exact_decimal(value: &Value) -> Option<Decimal> {
    match value {
        Value::Int(n) => Some(Decimal::from(*n)),
        Value::Decimal(d) => Some(*d),
        Value::Float(x) => Decimal::from_f64(*x),
        _ => None,
    }
}

fn integers<T: ArrowPrimitiveType>(values: &[&Value], path: &str) -> Result<ArrayRef>
where
    T::Native: TryFrom<i128>,
    PrimitiveArray<T>: From<Vec<Option<T::Native>>>,
{
    let wanted = format!("in {}", T::DATA_TYPE);
    let out = convert(values, path, &wanted, |v| {
        T::Native::try_from(integer(v)?).ok()
    })?;
    Ok(Arc::new(PrimitiveArray::<T>::from(out)))
}

/// Decimals at `scale`, each with at most `precision` digits.
fn decimals(
    values: &[&Value],
    path: &str,
    data_type: &DataType,
    precision: u8,
    scale: i8,
) -> Result<ArrayRef> {
    let wanted = format!(
        "in {data_type}; a cast to a decimal that holds every value fixes this, \
         as `x::(arrow.decimal(38,10))`"
    );
    // The coefficient at this scale.
    let coefficients = convert(values, path, &wanted, |v| {
        let d = exact_decimal(v)?;
        let coefficient = if scale >= 0 {
            d.rescale(scale as u32)?.coefficient()
        } else {
            let unit = 10i128.checked_pow(u32::from(scale.unsigned_abs()))?;
            let whole = d.to_i128()?;
            (whole % unit == 0).then(|| whole / unit)?
        };
        let held = 10u128
            .checked_pow(precision.into())
            .is_none_or(|limit| coefficient.unsigned_abs() < limit);
        held.then_some(coefficient)
    })?;
    let failed = |e: arrow_schema::ArrowError| PackageError(format!("column '{path}': {e}"));
    Ok(match data_type {
        DataType::Decimal32(..) => Arc::new(
            coefficients
                .into_iter()
                .map(|c| c.map(|c| c as i32))
                .collect::<Decimal32Array>()
                .with_precision_and_scale(precision, scale)
                .map_err(failed)?,
        ),
        DataType::Decimal64(..) => Arc::new(
            coefficients
                .into_iter()
                .map(|c| c.map(|c| c as i64))
                .collect::<Decimal64Array>()
                .with_precision_and_scale(precision, scale)
                .map_err(failed)?,
        ),
        DataType::Decimal256(..) => Arc::new(
            coefficients
                .into_iter()
                .map(|c| c.map(i256::from_i128))
                .collect::<Decimal256Array>()
                .with_precision_and_scale(precision, scale)
                .map_err(failed)?,
        ),
        _ => Arc::new(
            Decimal128Array::from(coefficients)
                .with_precision_and_scale(precision, scale)
                .map_err(failed)?,
        ),
    })
}

/// The Arrow decimal for a domain: the type's own precision and scale, else
/// 38 digits at the largest scale among the values.
fn decimal_type(
    precision: Option<u32>,
    scale: Option<u32>,
    bytes: u8,
    values: &[&Value],
) -> DataType {
    let scale = scale.unwrap_or_else(|| {
        let scales = values.iter().filter_map(|v| exact_decimal(v));
        scales.map(|d| d.normalized().scale()).max().unwrap_or(0)
    });
    let scale = scale.min(38) as i8;
    let precision = precision.unwrap_or(38).clamp(1, 76) as u8;
    let precision = precision.max(scale as u8);
    match bytes {
        4 if precision <= 9 => DataType::Decimal32(precision, scale),
        8 if precision <= 18 => DataType::Decimal64(precision, scale),
        _ if precision <= 38 => DataType::Decimal128(precision, scale),
        _ => DataType::Decimal256(precision, scale),
    }
}

/// `arrow.decimal(10,-2)` names its negative scale, which its domain does not.
fn negative_scale(primitive: &PrimitiveType) -> Option<(u8, i8)> {
    let arguments = primitive
        .qualified_name()
        .strip_prefix("arrow.decimal(")?
        .strip_suffix(')')?;
    let (precision, scale) = arguments.split_once(',')?;
    let scale: i8 = scale.parse().ok()?;
    (scale < 0).then_some((precision.parse().ok()?, scale))
}

/// The Arrow type of a primitive's values.
fn data_type_of(primitive: &PrimitiveType, values: &[&Value]) -> DataType {
    use DataType as D;
    let storage = primitive.storage();
    match primitive.domain() {
        Domain::Bool => D::Boolean,
        Domain::Integer { min, max } => match storage {
            Storage::Int { bytes: 1 } => D::Int8,
            Storage::Int { bytes: 2 } => D::Int16,
            Storage::Int { bytes: 4 } => D::Int32,
            Storage::Int { bytes: 8 } => D::Int64,
            Storage::UInt { bytes: 1 } => D::UInt8,
            Storage::UInt { bytes: 2 } => D::UInt16,
            Storage::UInt { bytes: 4 } => D::UInt32,
            Storage::UInt { bytes: 8 } => D::UInt64,
            _ if i64::try_from(*min).is_ok() && i64::try_from(*max).is_ok() => D::Int64,
            _ => D::Decimal128(38, 0),
        },
        Domain::Decimal { precision, scale } => {
            if let Some((precision, scale)) = negative_scale(primitive) {
                return D::Decimal128(precision.min(38), scale);
            }
            let bytes = match storage {
                Storage::Decimal { bytes } => *bytes,
                _ => 16,
            };
            decimal_type(*precision, *scale, bytes, values)
        }
        Domain::Float { bits: 32 } => D::Float32,
        Domain::Float { .. } => D::Float64,
        Domain::Bytes { .. } => match storage {
            Storage::FixedBytes(size) => D::FixedSizeBinary(*size as i32),
            _ => D::Binary,
        },
        Domain::Date => D::Date32,
        Domain::Timestamp { zoned, digits } => {
            let unit = match digits {
                0 => TimeUnit::Second,
                1..=3 => TimeUnit::Millisecond,
                4..=6 => TimeUnit::Microsecond,
                _ => TimeUnit::Nanosecond,
            };
            D::Timestamp(unit, zoned.then(|| "UTC".into()))
        }
        Domain::OneOf(_) => D::Dictionary(Box::new(D::Int32), Box::new(D::Utf8)),
        Domain::Text { .. } | Domain::Opaque(_) | Domain::Type | Domain::Dynamic => D::Utf8,
    }
}

fn texts(values: &[&Value], path: &str, one: impl Fn(&Value) -> Option<String>) -> Result<ArrayRef> {
    Ok(Arc::new(StringArray::from(convert(
        values, path, "a text", one,
    )?)))
}

fn timestamps(
    values: &[&Value],
    path: &str,
    unit: TimeUnit,
    zone: Option<Arc<str>>,
) -> Result<ArrayRef> {
    let (per, _) = per_second(unit);
    let wanted = format!("a timestamp that {} holds", DataType::Timestamp(unit, None));
    let out = convert(values, path, &wanted, |v| match v {
        Value::Timestamp(Timestamp { secs, nanos }) => {
            let step = 1_000_000_000 / per as u32;
            if nanos % step != 0 {
                return None;
            }
            let units = i128::from(*secs) * i128::from(per) + i128::from(nanos / step);
            i64::try_from(units).ok()
        }
        _ => None,
    })?;
    Ok(match unit {
        TimeUnit::Second => Arc::new(TimestampSecondArray::from(out).with_timezone_opt(zone)),
        TimeUnit::Millisecond => {
            Arc::new(TimestampMillisecondArray::from(out).with_timezone_opt(zone))
        }
        TimeUnit::Microsecond => {
            Arc::new(TimestampMicrosecondArray::from(out).with_timezone_opt(zone))
        }
        TimeUnit::Nanosecond => {
            Arc::new(TimestampNanosecondArray::from(out).with_timezone_opt(zone))
        }
    })
}

/// A dictionary of all the texts of the type, the same in every batch.
fn dictionary(values: &[&Value], path: &str, words: &[Arc<str>]) -> Result<ArrayRef> {
    let places: HashMap<&str, i32> = words.iter().map(|w| &**w).zip(0..).collect();
    let keys = convert(
        values,
        path,
        "one of the type's texts",
        |value| match value {
            Value::Text(text) => places.get(&**text).copied(),
            _ => None,
        },
    )?;
    let words = StringArray::from_iter_values(words.iter().map(|w| &**w));
    let array = DictionaryArray::<Int32Type>::try_new(Int32Array::from(keys), Arc::new(words))
        .map_err(|e| PackageError(format!("column '{path}': {e}")))?;
    Ok(Arc::new(array))
}

fn scalars(
    primitive: &PrimitiveType,
    values: &[&Value],
    chosen: Option<&DataType>,
    path: &str,
) -> Result<ArrayRef> {
    use DataType as D;
    let data_type = chosen
        .cloned()
        .unwrap_or_else(|| data_type_of(primitive, values));
    Ok(match &data_type {
        D::Boolean => Arc::new(BooleanArray::from(convert(
            values,
            path,
            "a bool",
            |v| match v {
                Value::Bool(b) => Some(*b),
                _ => None,
            },
        )?)),
        D::Int8 => integers::<Int8Type>(values, path)?,
        D::Int16 => integers::<Int16Type>(values, path)?,
        D::Int32 => integers::<Int32Type>(values, path)?,
        D::Int64 => integers::<Int64Type>(values, path)?,
        D::UInt8 => integers::<UInt8Type>(values, path)?,
        D::UInt16 => integers::<UInt16Type>(values, path)?,
        D::UInt32 => integers::<UInt32Type>(values, path)?,
        D::UInt64 => integers::<UInt64Type>(values, path)?,
        D::Float32 => {
            let out = convert(values, path, "a number", float)?;
            let narrow = out.into_iter().map(|x| x.map(|x| x as f32));
            Arc::new(narrow.collect::<Float32Array>())
        }
        D::Float64 => Arc::new(Float64Array::from(convert(
            values, path, "a number", float,
        )?)),
        D::Decimal32(p, s)
        | D::Decimal64(p, s)
        | D::Decimal128(p, s)
        | D::Decimal256(p, s) => decimals(values, path, &data_type, *p, *s)?,
        D::Binary => {
            let out = convert(values, path, "bytes", |v| match v {
                Value::Bytes(b) => Some(b.clone()),
                _ => None,
            })?;
            Arc::new(out.iter().map(|b| b.as_deref()).collect::<BinaryArray>())
        }
        D::FixedSizeBinary(size) => {
            let wanted = format!("{size} bytes");
            let out = convert(values, path, &wanted, |v| match v {
                Value::Bytes(b) if b.len() == *size as usize => Some(b.to_vec()),
                _ => None,
            })?;
            let array =
                FixedSizeBinaryArray::try_from_sparse_iter_with_size(out.into_iter(), *size)
                    .map_err(|e| PackageError(format!("column '{path}': {e}")))?;
            Arc::new(array)
        }
        D::Date32 => Arc::new(Date32Array::from(convert(
            values,
            path,
            "a date",
            |v| match v {
                Value::Date(d) => Some(*d),
                _ => None,
            },
        )?)),
        D::Timestamp(unit, zone) => timestamps(values, path, *unit, zone.clone())?,
        D::Dictionary(..) => {
            let Domain::OneOf(words) = primitive.domain() else {
                unreachable!("only a one-of type is written as a dictionary");
            };
            dictionary(values, path, words)?
        }
        D::Utf8 if *primitive.domain() == Domain::Dynamic => {
            // JSON has its own null, so a null value is a null slot.
            texts(values, path, |v| {
                let mut out = String::new();
                write_json(&mut out, v).then_some(out)
            })?
        }
        D::Utf8 => texts(values, path, |v| match v {
            Value::Text(t) => Some(t.to_string()),
            Value::Type(t) => Some(t.to_string()),
            _ => None,
        })?,
        other => {
            return Err(PackageError(format!(
                "column '{path}': {other} cannot be written"
            )))
        }
    })
}

/// The array of a column of `ty`; `chosen` is its data type in earlier batches.
fn build(
    ty: &NqlType,
    values: &[&Value],
    chosen: Option<&DataType>,
    path: &str,
) -> Result<ArrayRef> {
    match &ty.kind {
        Kind::Primitive(primitive) => scalars(primitive, values, chosen, path),
        Kind::List(list) => {
            // The items of all the lists, and where each list ends.
            let mut items = Vec::new();
            let mut lengths = Vec::with_capacity(values.len());
            let mut present = Vec::with_capacity(values.len());
            for &value in values {
                let length = match value {
                    Value::List(inner) => {
                        items.extend(inner);
                        inner.len()
                    }
                    Value::Null => 0,
                    other => return Err(problem(path, other, "a list")),
                };
                lengths.push(length);
                present.push(!matches!(value, Value::Null));
            }
            if i32::try_from(items.len()).is_err() {
                return Err(PackageError(format!(
                    "column '{path}': too many items for one batch"
                )));
            }
            let inner = match chosen {
                Some(DataType::List(field)) => Some(field.data_type()),
                _ => None,
            };
            let child = build(&list.item, &items, inner, &format!("{path}[]"))?;
            let item = Arc::new(field_of("item", &list.item, &child));
            let offsets = OffsetBuffer::from_lengths(lengths);
            let array = ListArray::try_new(item, offsets, child, nulls(present))
                .map_err(|e| PackageError(format!("column '{path}': {e}")))?;
            Ok(Arc::new(array))
        }
        Kind::Struct(record) => {
            // A column per field; under a null struct, its fields are null.
            let mut columns: Vec<Vec<&Value>> = record
                .fields
                .iter()
                .map(|_| Vec::with_capacity(values.len()))
                .collect();
            let mut present = Vec::with_capacity(values.len());
            for &value in values {
                if matches!(value, Value::Null) {
                    columns.iter_mut().for_each(|c| c.push(&Value::Null));
                } else {
                    let fields = fields_of_row(value, columns.len(), path)?;
                    columns.iter_mut().zip(fields).for_each(|(c, v)| c.push(v));
                }
                present.push(!matches!(value, Value::Null));
            }
            let mut fields = Vec::with_capacity(columns.len());
            let mut arrays = Vec::with_capacity(columns.len());
            for (i, (field, column)) in record.fields.iter().zip(&columns).enumerate() {
                let inner = match chosen {
                    Some(DataType::Struct(chosen)) => Some(chosen[i].data_type()),
                    _ => None,
                };
                let array = build(&field.ty, column, inner, &format!("{path}.{}", field.name))?;
                fields.push(field_of(&field.name, &field.ty, &array));
                arrays.push(array);
            }
            let array = StructArray::try_new(Fields::from(fields), arrays, nulls(present))
                .map_err(|e| PackageError(format!("column '{path}': {e}")))?;
            Ok(Arc::new(array))
        }
    }
}

fn nulls(present: Vec<bool>) -> Option<NullBuffer> {
    present
        .contains(&false)
        .then(|| NullBuffer::from(present))
}

/// A dynamic value as JSON; false for one that holds bytes or an error.
fn write_json(out: &mut String, value: &Value) -> bool {
    let string = |out: &mut String, s: &str| {
        out.push_str(&serde_json::to_string(s).expect("a string is JSON"));
    };
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Int(n) => out.push_str(&n.to_string()),
        Value::Decimal(d) => out.push_str(&d.to_string()),
        // JSON has no NaN or infinity: they are written as their names.
        Value::Float(x) if !x.is_finite() => string(out, &format_float(*x)),
        Value::Float(x) => out.push_str(&format_float(*x)),
        Value::Text(t) => string(out, t),
        Value::Date(days) => string(out, &nql::types::time::format_date(*days)),
        Value::Timestamp(t) => string(out, &t.format(false)),
        Value::Type(t) => string(out, &t.to_string()),
        Value::List(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                if !write_json(out, item) {
                    return false;
                }
            }
            out.push(']');
        }
        Value::Object(object) => {
            out.push('{');
            for (i, (key, item)) in object.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                string(out, key);
                out.push(':');
                if !write_json(out, item) {
                    return false;
                }
            }
            out.push('}');
        }
        Value::Bytes(_) | Value::Struct(_) | Value::Error(_) => return false,
    }
    true
}
