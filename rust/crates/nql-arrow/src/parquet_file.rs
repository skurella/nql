//! The `parquet` package: its files, and the row groups a filter can skip.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::fs::File;
use std::path::Path;

use arrow_schema::Schema;
use nql::package::prelude::*;
use nql::package::{Result, BATCH_ROWS};
use nql::types::decimal::Decimal;
use parquet::arrow::arrow_reader::statistics::StatisticsConverter;
use parquet::arrow::arrow_reader::{
    ArrowReaderMetadata, ArrowReaderOptions, ParquetRecordBatchReaderBuilder,
};
use parquet::arrow::ProjectionMask;
use parquet::basic::{Compression, GzipLevel, Type as PhysicalType, ZstdLevel};
use parquet::file::properties::WriterProperties;

use crate::files::{self, failed, FileBatches, FileWriter, Format, Settings};

/// The `parquet` package.
pub struct Parquet;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct WriteOptions {
    location: Option<String>,
    path: Option<String>,
    compression: Option<String>,
    row_group_rows: Option<usize>,
}

fn compression(name: &str) -> Result<Compression> {
    Ok(match name {
        "zstd" => Compression::ZSTD(ZstdLevel::default()),
        "snappy" => Compression::SNAPPY,
        "lz4" => Compression::LZ4_RAW,
        "gzip" => Compression::GZIP(GzipLevel::default()),
        "none" => Compression::UNCOMPRESSED,
        other => {
            return Err(PackageError(format!(
                "compression '{other}' is not one of zstd, snappy, lz4, gzip, none"
            )))
        }
    })
}

impl Package for Parquet {
    fn manifest(&self) -> Manifest {
        Manifest::new("parquet", "Parquet files")
            .extensions(&["parquet"])
            .option("path", "a file; to read, also a directory or a glob")
            .option("compression", "zstd (default), snappy, lz4, gzip, none")
            .option("row_group_rows", "the most rows in a row group written")
            .writes()
    }

    fn open(&self, options: Options, _context: &Context) -> Result<Source> {
        files::open(Format::Parquet, options)
    }

    fn create(&self, options: Options) -> Result<Box<dyn Writer>> {
        let options: WriteOptions = options.parse()?;
        let codec = compression(options.compression.as_deref().unwrap_or("zstd"))?;
        let mut properties = WriterProperties::builder().set_compression(codec);
        if let Some(rows) = options.row_group_rows {
            if rows == 0 {
                return Err(PackageError::new("row_group_rows must be above 0"));
            }
            properties = properties.set_max_row_group_row_count(Some(rows));
        }
        let settings = Settings::Parquet(Box::new(properties.build()));
        let writer = FileWriter::new(options.location, options.path, settings)?;
        Ok(Box::new(writer))
    }
}

fn open(path: &Path) -> Result<ParquetRecordBatchReaderBuilder<File>> {
    let file = File::open(path).map_err(|e| failed(path, e))?;
    ParquetRecordBatchReaderBuilder::try_new(file).map_err(|e| failed(path, e))
}

pub(crate) fn schema(path: &Path) -> Result<Schema> {
    Ok(open(path)?.schema().as_ref().clone())
}

/// The batches of one file: the named columns of the row groups that may hold a
/// row the filter keeps. Without a filter, `skip` and `take` are applied here,
/// as far as this file goes; `skip` is left with what is still to be skipped.
pub(crate) fn batches(
    path: &Path,
    columns: &[String],
    filter: &[RowExpr],
    skip: &mut u64,
    take: u64,
) -> Result<FileBatches> {
    let builder = open(path)?;
    let schema = builder.schema().clone();
    let roots = columns.iter().filter_map(|c| schema.index_of(c).ok());
    let mask = ProjectionMask::roots(builder.parquet_schema(), roots);
    let rows = builder.metadata().file_metadata().num_rows().max(0) as u64;
    let mut builder = builder.with_projection(mask).with_batch_size(BATCH_ROWS);
    if filter.is_empty() {
        // The whole file may be before what is asked for.
        if *skip >= rows {
            *skip -= rows;
            return Ok(Box::new(std::iter::empty()));
        }
        if *skip > 0 {
            builder = builder.with_offset(*skip as usize);
            *skip = 0;
        }
        if let Ok(take) = usize::try_from(take) {
            builder = builder.with_limit(take);
        }
    } else {
        let groups = kept_groups(path, filter)?;
        builder = builder.with_row_groups(groups);
    }
    let reader = builder.build().map_err(|e| failed(path, e))?;
    Ok(Box::new(reader))
}

// --- Skipping row groups ----------------------------------------------------

/// The comparisons that statistics can refute.
const COMPARISONS: [&str; 5] = ["=", "<", "<=", ">", ">="];

/// A column compared with a literal, the column on the left.
struct Comparison<'a> {
    column: &'a str,
    operator: &'a str,
    literal: &'a Value,
}

fn comparison(expression: &RowExpr) -> Option<Comparison<'_>> {
    let RowExpr::Call(operator, arguments, _) = expression else {
        return None;
    };
    let operator = *COMPARISONS.iter().find(|c| **c == &**operator)?;
    match arguments.as_slice() {
        [RowExpr::Field(column, _), RowExpr::Literal(literal, _)] => Some(Comparison {
            column,
            operator,
            literal,
        }),
        [RowExpr::Literal(literal, _), RowExpr::Field(column, _)] => Some(Comparison {
            column,
            operator: match operator {
                "<" => ">",
                "<=" => ">=",
                ">" => "<",
                ">=" => "<=",
                other => other,
            },
            literal,
        }),
        _ => None,
    }
}

/// The two sides of an `and` or an `or`.
fn junction<'a>(expression: &'a RowExpr, name: &str) -> Option<(&'a RowExpr, &'a RowExpr)> {
    match expression {
        RowExpr::Call(called, arguments, _) if &**called == name => match arguments.as_slice() {
            [left, right] => Some((left, right)),
            _ => None,
        },
        _ => None,
    }
}

/// Whether statistics can ever show that no row of a group passes.
pub(crate) fn can_skip(expression: &RowExpr, fields: &[FieldDef]) -> bool {
    if let Some((left, right)) = junction(expression, "and") {
        return can_skip(left, fields) || can_skip(right, fields);
    }
    if let Some((left, right)) = junction(expression, "or") {
        return can_skip(left, fields) && can_skip(right, fields);
    }
    let Some(comparison) = comparison(expression) else {
        return false;
    };
    let Some(field) = fields.iter().find(|f| f.name == comparison.column) else {
        return false;
    };
    let Kind::Primitive(primitive) = &field.ty.kind else {
        return false;
    };
    // Not a type compared as text of another form (times, durations), nor a
    // decimal that may hold error values.
    match primitive.domain() {
        Domain::Bool
        | Domain::Integer { .. }
        | Domain::Float { .. }
        | Domain::Text { .. }
        | Domain::Date
        | Domain::Timestamp { .. } => true,
        Domain::Decimal { precision, .. } => precision.is_some_and(|p| p <= 38),
        _ => false,
    }
}

/// How a bound compares with a literal, and whether exactly: a comparison in
/// floats rounds, so there a tie proves nothing. None where they cannot be
/// compared.
fn compare(bound: &Value, literal: &Value) -> Option<(Ordering, bool)> {
    let decimal = |v: &Value| match v {
        Value::Int(n) => Some(Decimal::from(*n)),
        Value::Decimal(d) => Some(*d),
        _ => None,
    };
    let float = |v: &Value| match v {
        Value::Float(x) => Some(*x),
        other => decimal(other).map(|d| d.to_f64()),
    };
    match (bound, literal) {
        (Value::Float(a), Value::Float(b)) => Some((a.partial_cmp(b)?, true)),
        (Value::Float(_), _) | (_, Value::Float(_)) => {
            Some((float(bound)?.partial_cmp(&float(literal)?)?, false))
        }
        (Value::Text(a), Value::Text(b)) => Some((a.cmp(b), true)),
        (Value::Bool(a), Value::Bool(b)) => Some((a.cmp(b), true)),
        (Value::Date(a), Value::Date(b)) => Some((a.cmp(b), true)),
        (Value::Timestamp(a), Value::Timestamp(b)) => Some((a.cmp(b), true)),
        _ => Some((decimal(bound)?.cmp(&decimal(literal)?), true)),
    }
}

/// Whether a value between `min` and `max` may satisfy `operator literal`. A
/// bound that is unknown (null) or does not compare keeps the group.
fn may_hold(operator: &str, min: &Value, max: &Value, literal: &Value) -> bool {
    let low = compare(min, literal);
    let high = compare(max, literal);
    // NaN bounds say nothing about the other values.
    let nan = |v: &Value| matches!(v, Value::Float(x) if x.is_nan());
    if nan(min) || nan(max) {
        return true;
    }
    let above = matches!(low, Some((Ordering::Greater, _)));
    let below = matches!(high, Some((Ordering::Less, _)));
    match operator {
        "=" => !(above || below),
        "<" => !(above || matches!(low, Some((Ordering::Equal, true)))),
        "<=" => !above,
        ">" => !(below || matches!(high, Some((Ordering::Equal, true)))),
        ">=" => !below,
        _ => true,
    }
}

/// The bounds of a column in each row group, null where they are not known.
struct Bounds {
    min: Vec<Value>,
    max: Vec<Value>,
}

/// Read with the Parquet schema's own types, not the Arrow types a writer
/// noted, whose units the statistics need not be in.
fn bounds(metadata: &ArrowReaderMetadata, column: &str) -> Option<Bounds> {
    let parquet = metadata.metadata();
    let descriptor = parquet.file_metadata().schema_descr();
    let converter = StatisticsConverter::try_new(column, metadata.schema(), descriptor)
        .ok()?
        .with_column_orders(parquet.file_metadata().column_orders().map(Vec::as_slice));
    let index = converter.parquet_column_index()?;
    if descriptor.column(index).physical_type() == PhysicalType::INT96 {
        return None;
    }
    let field = metadata.schema().field_with_name(column).ok()?;
    let groups = parquet.row_groups();
    let min = converter.row_group_mins(groups.iter()).ok()?;
    let max = converter.row_group_maxes(groups.iter()).ok()?;
    let mut bounds = Bounds {
        min: crate::decode::values(field, &min),
        max: crate::decode::values(field, &max),
    };
    // The old statistics fields were ordered by signed bytes.
    for (i, group) in groups.iter().enumerate() {
        let statistics = group.column(index).statistics();
        if statistics.is_none_or(|s| s.is_min_max_deprecated()) {
            bounds.min[i] = Value::Null;
            bounds.max[i] = Value::Null;
        }
    }
    Some(bounds)
}

/// Whether row group `group` may hold a row for which `expression` is true. A
/// comparison with null is not true, so nulls never keep a group.
fn may_match<'a>(
    expression: &'a RowExpr,
    group: usize,
    metadata: &ArrowReaderMetadata,
    known: &mut HashMap<&'a str, Option<Bounds>>,
) -> bool {
    if let Some((left, right)) = junction(expression, "and") {
        return may_match(left, group, metadata, known) && may_match(right, group, metadata, known);
    }
    if let Some((left, right)) = junction(expression, "or") {
        return may_match(left, group, metadata, known) || may_match(right, group, metadata, known);
    }
    let Some(comparison) = comparison(expression) else {
        return true;
    };
    // Read once for all the groups.
    let bounds = known
        .entry(comparison.column)
        .or_insert_with(|| bounds(metadata, comparison.column));
    let Some(bounds) = bounds else {
        return true;
    };
    may_hold(
        comparison.operator,
        &bounds.min[group],
        &bounds.max[group],
        comparison.literal,
    )
}

/// The row groups of a file that may hold a row every filter keeps.
pub(crate) fn kept_groups(path: &Path, filter: &[RowExpr]) -> Result<Vec<usize>> {
    let file = File::open(path).map_err(|e| failed(path, e))?;
    let options = ArrowReaderOptions::new().with_skip_arrow_metadata(true);
    let metadata = ArrowReaderMetadata::load(&file, options).map_err(|e| failed(path, e))?;
    let fields = crate::types::fields_of(&schema(path)?);
    let filter: Vec<&RowExpr> = filter.iter().filter(|f| can_skip(f, &fields)).collect();
    let groups = 0..metadata.metadata().num_row_groups();
    let mut known = HashMap::new();
    Ok(groups
        .filter(|&group| {
            filter
                .iter()
                .all(|f| may_match(f, group, &metadata, &mut known))
        })
        .collect())
}
