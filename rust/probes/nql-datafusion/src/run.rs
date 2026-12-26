//! A table's reader: a `Request` as a DataFrame, and its batches as rows.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use datafusion::arrow::array::{new_null_array, ArrayRef, Int32Array, RecordBatch};
use datafusion::arrow::datatypes::{DataType, Field, Schema, SchemaRef};
use datafusion::common::JoinType;
use datafusion::datasource::MemTable;
use datafusion::functions_aggregate::expr_fn::{bool_and, bool_or, count, max, min, sum};
use datafusion::functions_window::expr_fn::row_number;
use datafusion::logical_expr::{cast, lit, Expr, ExprFunctionExt, SortExpr};
use datafusion::prelude::{ident, DataFrame, ParquetReadOptions, SessionConfig, SessionContext};
use datafusion::scalar::ScalarValue;
use nql::package::prelude::*;
use nql::package::{Aggregation, BATCH_ROWS};
use nql::types::decimal::Decimal;

use crate::expr::{column, compile, literal, normal, Kind};
use crate::position::{Positioned, FILE, ROW};

/// A runtime and DataFusion's session.
pub struct Engine {
    runtime: tokio::runtime::Runtime,
    context: SessionContext,
}

impl Engine {
    pub fn new() -> Result<Engine> {
        // Partitions must stay the parts of the files, in order, and a join's
        // output in the order of its probe side.
        let config = SessionConfig::new()
            .set_bool(
                "datafusion.execution.enable_file_stream_work_stealing",
                false,
            )
            .set_bool("datafusion.optimizer.enable_round_robin_repartition", false)
            .set_bool("datafusion.optimizer.repartition_joins", false)
            .set_bool("datafusion.optimizer.join_reordering", false)
            // Split small files too, so that the tests split theirs.
            .set_usize("datafusion.optimizer.repartition_file_min_size", 1);
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()?;
        Ok(Engine {
            runtime,
            context: SessionContext::new_with_config(config),
        })
    }

    /// Waits for `future`, dropping it where the run is cancelled.
    fn wait<T>(&self, run: &Run, future: impl Future<Output = Result<T>>) -> Result<T> {
        self.runtime.block_on(async {
            let cancelled = async {
                while !run.is_cancelled() {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            };
            tokio::select! {
                result = future => result,
                () = cancelled => Err(PackageError::cancelled()),
            }
        })
    }
}

fn failed(error: impl std::fmt::Display) -> PackageError {
    PackageError(format!("datafusion: {error}"))
}

pub(crate) struct TableReader {
    engine: Arc<Engine>,
    /// The files, in the order their rows come in.
    files: Vec<PathBuf>,
    schema: SchemaRef,
    /// An upper bound of the rows.
    rows: u64,
    fields: Vec<FieldDef>,
    /// Reads rows where there is nothing to compute.
    whole: Arc<dyn Reader>,
}

impl TableReader {
    pub(crate) fn new(
        engine: Arc<Engine>,
        path: &Path,
        row: NqlType,
        whole: Arc<dyn Reader>,
    ) -> Result<TableReader> {
        let files = if path.is_dir() {
            let mut files = Vec::new();
            for entry in std::fs::read_dir(path)? {
                let file = entry?.path();
                if file.extension().is_some_and(|e| e == "parquet") {
                    files.push(file);
                }
            }
            files.sort();
            files
        } else {
            vec![path.to_path_buf()]
        };
        let files: Vec<PathBuf> = files
            .iter()
            .map(std::fs::canonicalize)
            .collect::<std::io::Result<_>>()?;
        let mut rows = 0;
        let mut schema: Option<SchemaRef> = None;
        for file in &files {
            use datafusion::parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;
            let opened = std::fs::File::open(file)?;
            let builder = ParquetRecordBatchReaderBuilder::try_new(opened).map_err(failed)?;
            rows += builder.metadata().file_metadata().num_rows().max(0) as u64;
            schema.get_or_insert_with(|| builder.schema().clone());
        }
        let Kind_::Struct(record) = &row.kind else {
            unreachable!("a record");
        };
        Ok(TableReader {
            engine,
            files,
            schema: schema.ok_or_else(|| failed("no files"))?,
            rows,
            fields: record.fields.clone(),
            whole,
        })
    }
}

use nql::types::element::Kind as Kind_;

/// What a request is in DataFusion.
struct Plan {
    filter: Vec<Expr>,
    order: Vec<SortExpr>,
    aggregates: Option<Vec<(Aggregation, Folds)>>,
    /// The columns a read of rows gives.
    columns: Vec<String>,
}

/// The DataFusion aggregates one NQL aggregate is made of.
struct Folds(Vec<Expr>);

impl TableReader {
    fn plan(&self, request: &Request) -> Option<Plan> {
        let schema = &self.schema;
        let mut filter = Vec::new();
        for condition in &request.filter {
            let compiled = compile(condition, schema)?;
            if compiled.kind != Kind::Bool {
                return None;
            }
            filter.push(compiled.expr);
        }
        let mut order = Vec::new();
        for (expression, direction) in &request.order {
            let compiled = compile(expression, schema)?;
            let expr = match compiled.kind {
                Kind::Float => normal(compiled.expr),
                _ => compiled.expr,
            };
            // Null is after every value, and a descending order is the whole
            // order reversed.
            let ascending = *direction == Direction::Ascending;
            order.push(expr.sort(ascending, !ascending));
        }
        for key in &request.by {
            column(schema, key).filter(|c| c.kind != Kind::Float)?;
        }
        let aggregates = match &request.aggregate {
            None => None,
            Some(list) => Some(
                list.iter()
                    .map(|a| Some((a.clone(), self.folds(a, request)?)))
                    .collect::<Option<Vec<_>>>()?,
            ),
        };
        let columns = self
            .fields
            .iter()
            .map(|f| f.name.clone())
            .filter(|name| request.uses(name))
            .collect();
        Some(Plan {
            filter,
            order,
            aggregates,
            columns,
        })
    }

    fn folds(&self, aggregate: &Aggregation, request: &Request) -> Option<Folds> {
        let name = &*aggregate.function;
        // `count` counts rows, whatever the operand holds.
        if name == "count" {
            return Some(Folds(vec![count(lit(1_i64))]));
        }
        let operand = aggregate.operand.as_ref()?;
        let RowExpr::Field(field, _) = operand else {
            return None;
        };
        // SQL leaves nulls out, which NQL has no rule for.
        let nullable = self.schema.field_with_name(field).ok()?.is_nullable();
        let filtered = request.filter.iter().any(|condition| {
            matches!(condition, RowExpr::Call(call, arguments, _)
                if &**call == "has_value" && arguments.first() == Some(operand))
        });
        if nullable && !filtered {
            return None;
        }
        let c = column(&self.schema, field)?;
        let fold = match (name, c.kind) {
            // DataFusion's integer sum wraps: kept in `i64` only where the
            // whole table cannot overflow it.
            ("sum", Kind::Int(magnitude)) if magnitude <= u32::MAX.into() => {
                let bound = u128::from(magnitude) * u128::from(self.rows);
                if bound <= i64::MAX as u128 {
                    vec![sum(cast(c.expr, DataType::Int64))]
                } else {
                    vec![sum(cast(c.expr, DataType::Decimal128(38, 0)))]
                }
            }
            ("sum", Kind::Int(magnitude)) if magnitude <= 1 << 63 => {
                vec![sum(cast(c.expr, DataType::Decimal128(38, 0)))]
            }
            ("sum", Kind::Decimal(_, scale)) => {
                vec![sum(cast(c.expr, DataType::Decimal128(38, scale)))]
            }
            // The mean in memory is the sum in floats over the count: exact,
            // and so the same, while the sum stays below 2^53.
            ("avg", Kind::Int(magnitude)) if magnitude <= 1 << 31 && self.rows <= 1 << 22 => {
                vec![sum(cast(c.expr.clone(), DataType::Int64)), count(c.expr)]
            }
            (
                "min",
                Kind::Int(_) | Kind::Decimal(..) | Kind::Text | Kind::Date | Kind::Timestamp,
            ) => {
                vec![min(c.expr)]
            }
            (
                "max",
                Kind::Int(_) | Kind::Decimal(..) | Kind::Text | Kind::Date | Kind::Timestamp,
            ) => {
                vec![max(c.expr)]
            }
            ("any", Kind::Bool) => vec![bool_or(c.expr)],
            ("all", Kind::Bool) => vec![bool_and(c.expr)],
            // A float sum depends on the order it is added in.
            _ => return None,
        };
        Some(Folds(fold))
    }

    /// The DataFrame of a request, and the column that holds the key's index.
    async fn frame(&self, keys: &[Key], request: &Request, plan: &Plan) -> Result<DataFrame> {
        let context = &self.engine.context;
        let keyed = !request.by.is_empty();
        // Order, and which rows a limit takes, need each row's place.
        let positioned = !plan.order.is_empty() || request.limit.is_some();
        let mut frame = if positioned {
            let provider = Positioned::new(self.files.clone(), self.schema.clone());
            context.read_table(Arc::new(provider)).map_err(failed)?
        } else {
            let paths: Vec<String> = self
                .files
                .iter()
                .map(|f| f.to_string_lossy().into_owned())
                .collect();
            context
                .read_parquet(paths, ParquetReadOptions::default())
                .await
                .map_err(failed)?
        };
        if keyed {
            // The keys are the build side, so the table's order is kept.
            let keys = self.key_table(keys, &request.by)?;
            let names: Vec<String> = (0..request.by.len()).map(|i| format!("__k{i}")).collect();
            let left: Vec<&str> = names.iter().map(String::as_str).collect();
            let right: Vec<&str> = request.by.iter().map(String::as_str).collect();
            frame = context
                .read_table(Arc::new(keys))
                .map_err(failed)?
                .join(frame, JoinType::Inner, &left, &right, None)
                .map_err(failed)?;
        }
        for condition in &plan.filter {
            frame = frame.filter(condition.clone()).map_err(failed)?;
        }
        let mut order = plan.order.clone();
        if positioned {
            order.push(ident(FILE).sort(true, false));
            order.push(ident(ROW).sort(true, false));
        }
        let key = ident("__key").sort(true, false);
        if let Some(limit) = request.limit {
            if keyed {
                let row = row_number()
                    .partition_by(vec![ident("__key")])
                    .order_by(order.clone())
                    .build()
                    .map_err(failed)?;
                frame = frame.window(vec![row.alias("__n")]).map_err(failed)?;
                let skip = i64::try_from(limit.skip).unwrap_or(i64::MAX);
                frame = frame
                    .filter(cast(ident("__n"), DataType::Int64).gt(lit(skip)))
                    .map_err(failed)?;
                if let Some(take) = limit.take {
                    let end = skip.saturating_add(i64::try_from(take).unwrap_or(i64::MAX));
                    frame = frame
                        .filter(cast(ident("__n"), DataType::Int64).lt_eq(lit(end)))
                        .map_err(failed)?;
                }
                order.insert(0, key.clone());
                frame = frame.sort(order.clone()).map_err(failed)?;
            } else {
                let skip = usize::try_from(limit.skip).unwrap_or(usize::MAX);
                let take = limit.take.and_then(|t| usize::try_from(t).ok());
                frame = frame
                    .sort(order.clone())
                    .map_err(failed)?
                    .limit(skip, take)
                    .map_err(failed)?;
            }
        } else if positioned && plan.aggregates.is_none() {
            if keyed {
                order.insert(0, key);
            }
            frame = frame.sort(order).map_err(failed)?;
        }
        match &plan.aggregates {
            Some(aggregates) => {
                let group = if keyed { vec![ident("__key")] } else { vec![] };
                let folds = aggregates
                    .iter()
                    .flat_map(|(_, folds)| folds.0.iter().cloned())
                    .enumerate()
                    .map(|(i, fold)| fold.alias(format!("__a{i}")))
                    .collect();
                frame.aggregate(group, folds).map_err(failed)
            }
            None => {
                let mut select: Vec<Expr> = plan.columns.iter().map(ident).collect();
                if keyed {
                    select.push(ident("__key"));
                }
                // With nothing to select, the rows are still counted.
                if select.is_empty() {
                    select.push(lit(true).alias("__one"));
                }
                frame.select(select).map_err(failed)
            }
        }
    }

    /// The keys that the columns can equal, each with its index.
    fn key_table(&self, keys: &[Key], by: &[String]) -> Result<MemTable> {
        let types: Vec<&DataType> = by
            .iter()
            .map(|name| self.schema.field_with_name(name).map(Field::data_type))
            .collect::<std::result::Result<_, _>>()
            .map_err(failed)?;
        let mut indexes = Vec::new();
        let mut columns: Vec<Vec<ScalarValue>> = vec![Vec::new(); by.len()];
        for (index, key) in keys.iter().enumerate() {
            let values: Option<Vec<ScalarValue>> = key
                .iter()
                .zip(&types)
                .map(|(value, data_type)| {
                    let found = literal(value, data_type)?;
                    (found.data_type() == **data_type).then_some(found)
                })
                .collect();
            if let Some(values) = values {
                indexes.push(index as i32);
                columns.iter_mut().zip(values).for_each(|(c, v)| c.push(v));
            }
        }
        let mut fields = vec![Field::new("__key", DataType::Int32, false)];
        let mut arrays: Vec<ArrayRef> = vec![Arc::new(Int32Array::from(indexes))];
        for (i, (values, data_type)) in columns.into_iter().zip(types).enumerate() {
            let array = if values.is_empty() {
                new_null_array(data_type, 0)
            } else {
                ScalarValue::iter_to_array(values).map_err(failed)?
            };
            fields.push(Field::new(format!("__k{i}"), data_type.clone(), true));
            arrays.push(array);
        }
        let schema = Arc::new(Schema::new(fields));
        let batch = RecordBatch::try_new(schema.clone(), arrays).map_err(failed)?;
        MemTable::try_new(schema, vec![vec![batch]]).map_err(failed)
    }

    /// The rows of the batches, each with its key's index.
    fn rows(&self, plan: &Plan, batch: &RecordBatch) -> Result<Vec<(usize, Value)>> {
        let keys: Vec<usize> = match batch.column_by_name("__key") {
            Some(column) => column
                .as_any()
                .downcast_ref::<Int32Array>()
                .ok_or_else(|| failed("a key index"))?
                .values()
                .iter()
                .map(|&k| k as usize)
                .collect(),
            None => vec![0; batch.num_rows()],
        };
        let rows = match &plan.aggregates {
            Some(aggregates) => {
                let start =
                    batch.num_columns() - aggregates.iter().map(|(_, f)| f.0.len()).sum::<usize>();
                let columns: Vec<ArrayRef> = batch.columns()[start..].to_vec();
                (0..batch.num_rows())
                    .map(|row| {
                        let cells = batch_row(&columns, row);
                        let mut cells = cells.into_iter();
                        let values = aggregates.iter().map(|(aggregate, folds)| {
                            let parts: Vec<Value> = cells.by_ref().take(folds.0.len()).collect();
                            folded(aggregate, parts)
                        });
                        Value::Struct(values.collect())
                    })
                    .collect()
            }
            None => {
                // Every field of the type, null where it was not read.
                let mut fields = Vec::new();
                let mut arrays = Vec::new();
                for field in &self.fields {
                    let read = batch.schema_ref().column_with_name(&field.name);
                    match read {
                        Some((i, arrow)) => {
                            fields.push(arrow.clone());
                            arrays.push(batch.column(i).clone());
                        }
                        None => {
                            fields.push(Field::new(&field.name, DataType::Null, true));
                            arrays.push(new_null_array(&DataType::Null, batch.num_rows()));
                        }
                    }
                }
                let options = datafusion::arrow::array::RecordBatchOptions::new()
                    .with_row_count(Some(batch.num_rows()));
                let schema = Arc::new(Schema::new(fields));
                let full =
                    RecordBatch::try_new_with_options(schema, arrays, &options).map_err(failed)?;
                nql_arrow::batch_to_rows(&full)
            }
        };
        Ok(keys.into_iter().zip(rows).collect())
    }
}

fn batch_row(columns: &[ArrayRef], row: usize) -> Vec<Value> {
    let arrays: Vec<(String, ArrayRef)> = columns
        .iter()
        .enumerate()
        .map(|(i, c)| (i.to_string(), c.slice(row, 1)))
        .collect();
    let batch =
        RecordBatch::try_from_iter_with_nullable(arrays.into_iter().map(|(n, a)| (n, a, true)))
            .expect("columns of one length");
    match nql_arrow::batch_to_rows(&batch).pop() {
        Some(Value::Struct(values)) => values,
        _ => Vec::new(),
    }
}

/// One aggregate from DataFusion's values, which are null for no rows.
fn folded(aggregate: &Aggregation, parts: Vec<Value>) -> Value {
    let mut parts = parts.into_iter();
    let first = parts.next().expect("a column");
    if first == Value::Null {
        return aggregate.empty.clone();
    }
    let number = |v: &Value| match v {
        Value::Int(n) => i128::from(*n),
        Value::Decimal(d) => d.to_i128().expect("a whole sum"),
        _ => 0,
    };
    match &*aggregate.function {
        "sum" => match aggregate.ty.domain() {
            Domain::Integer { min, max } => {
                let sum = number(&first);
                if !(*min..=*max).contains(&sum) {
                    return Value::Error("integer overflow".into());
                }
                // A type past `i64` holds its values as decimals.
                match i64::try_from(sum) {
                    Ok(sum) if *max <= i128::from(i64::MAX) => Value::Int(sum),
                    _ => Value::Decimal(Decimal::from_i128(sum)),
                }
            }
            _ => first,
        },
        "avg" => match number(&parts.next().expect("a count")) {
            0 => aggregate.empty.clone(),
            count => Value::Float(number(&first) as f64 / count as f64),
        },
        _ => first,
    }
}

impl Reader for TableReader {
    fn read(&self, keys: &[Key], request: &Request, run: &Run) -> Result<Batches> {
        let only_fields = Request {
            fields: request.fields.clone(),
            ..Request::default()
        };
        if *request == only_fields {
            return self.whole.read(keys, request, run);
        }
        let plan = self
            .plan(request)
            .ok_or_else(|| failed("a request that was not accepted"))?;
        let batches = self.engine.wait(run, async {
            let frame = self.frame(keys, request, &plan).await?;
            // Partition by partition, which is the order of the files.
            frame.collect_partitioned().await.map_err(failed)
        })?;
        let keyed = !request.by.is_empty();
        let mut rows = Vec::new();
        for batch in batches.iter().flatten() {
            if run.is_cancelled() {
                return Err(PackageError::cancelled());
            }
            rows.extend(self.rows(&plan, batch)?);
        }
        let mut rows = rows.into_iter();
        Ok(Batches::new(std::iter::from_fn(move || {
            let batch: Vec<(usize, Value)> = rows.by_ref().take(BATCH_ROWS).collect();
            if batch.is_empty() {
                return None;
            }
            Some(Ok(if keyed {
                Batch::keyed(batch)
            } else {
                Batch::of_rows(batch.into_iter().map(|(_, row)| row).collect())
            }))
        })))
    }

    fn accept(&self, request: &Request) -> Accept {
        match self.plan(request) {
            Some(_) => Accept::Exactly,
            None => Accept::No,
        }
    }

    fn describe(&self, request: &Request) -> String {
        let mut line = format!("datafusion {}", self.files[0].display());
        let filters: Vec<String> = request.filter.iter().map(ToString::to_string).collect();
        if !filters.is_empty() {
            line = format!("{line} where {}", filters.join(" and "));
        }
        if let Some(aggregates) = &request.aggregate {
            let names: Vec<&str> = aggregates.iter().map(|a| &*a.function).collect();
            line = format!("{line} aggregate {}", names.join(", "));
        }
        if !request.order.is_empty() {
            line = format!("{line} ordered");
        }
        if let Some(limit) = request.limit {
            line = format!("{line} limit {:?}", limit.take);
        }
        line
    }
}
