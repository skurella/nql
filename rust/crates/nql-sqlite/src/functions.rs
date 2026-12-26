//! SQL functions that answer by the decoder itself, so that what a pushed
//! query takes for an error value, or for the least, is what a read does.

use nql::types::order::compare_present;
use nql::types::value::Value;
use rusqlite::functions::{Aggregate, Context, FunctionFlags};
use rusqlite::types::Value as SqlValue;
use rusqlite::Connection;

use crate::read::value;
use crate::types::ColumnType;

/// The name of the function that is true of the values a column of `ty` reads
/// as errors.
pub fn error(ty: ColumnType) -> String {
    format!("nql_error_{}", ty.key())
}

/// The suffix of `nql_min_…` and `nql_max_…` for a type whose values SQLite
/// orders otherwise than NQL does.
pub fn extreme(ty: ColumnType) -> Option<&'static str> {
    (ty == ColumnType::Datetime).then(|| ty.key())
}

pub fn register(connection: &Connection) -> rusqlite::Result<()> {
    let flags = FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC;
    for ty in ColumnType::ALL {
        let primitive = ty.primitive();
        connection.create_scalar_function(&error(ty), 1, flags, move |context| {
            let read = value(context.get_raw(0), &primitive);
            Ok(matches!(read, Value::Error(_)))
        })?;
        if let Some(suffix) = extreme(ty) {
            for (name, greatest) in [("min", false), ("max", true)] {
                let aggregate = Extreme { ty, greatest };
                let name = format!("nql_{name}_{suffix}");
                connection.create_aggregate_function(&name, 1, flags, aggregate)?;
            }
        }
    }
    Ok(())
}

/// The first of the least (or greatest) values, as it is stored. Error values
/// are left to the query to find.
struct Extreme {
    ty: ColumnType,
    greatest: bool,
}

type Best = Option<(Value, SqlValue)>;

impl Aggregate<Best, SqlValue> for Extreme {
    fn init(&self, _: &mut Context<'_>) -> rusqlite::Result<Best> {
        Ok(None)
    }

    fn step(&self, context: &mut Context<'_>, best: &mut Best) -> rusqlite::Result<()> {
        let read = value(context.get_raw(0), &self.ty.primitive());
        if matches!(read, Value::Null | Value::Error(_)) {
            return Ok(());
        }
        let better = match best {
            Some((best, _)) => {
                let order = compare_present(&read, best);
                if self.greatest {
                    order.is_gt()
                } else {
                    order.is_lt()
                }
            }
            None => true,
        };
        if better {
            *best = Some((read, context.get::<SqlValue>(0)?));
        }
        Ok(())
    }

    fn finalize(&self, _: &mut Context<'_>, best: Option<Best>) -> rusqlite::Result<SqlValue> {
        Ok(best.flatten().map_or(SqlValue::Null, |(_, stored)| stored))
    }
}
