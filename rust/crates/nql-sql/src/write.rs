//! What the writers of tables share: the columns and cells of a result.

use nql::package::{PackageError, Result};
use nql::types::element::Kind;
use nql::types::ty::NqlType;
use nql::types::value::Value;

/// What to do where the table is there already.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// Fail.
    #[default]
    Create,
    /// Add rows to it; create it where it is not there.
    Append,
    /// Drop it and create it anew.
    Replace,
}

impl Mode {
    pub fn parse(text: Option<&str>) -> Result<Mode> {
        match text {
            None | Some("create") => Ok(Mode::Create),
            Some("append") => Ok(Mode::Append),
            Some("replace") => Ok(Mode::Replace),
            Some(other) => Err(PackageError::new(format!(
                "mode is create, append or replace, not '{other}'"
            ))),
        }
    }
}

/// The result of a query as a table: a list's elements are its rows, a
/// struct's fields its columns, and any other element a column `value`.
pub struct ResultShape {
    element: NqlType,
    list: bool,
    pub columns: Vec<(String, NqlType)>,
    written: u64,
}

impl ResultShape {
    pub fn new(ty: &NqlType) -> Result<ResultShape> {
        let (element, list) = match &ty.kind {
            Kind::List(list) => ((*list.item).clone(), true),
            _ => (ty.clone(), false),
        };
        let columns = match &element.kind {
            Kind::Struct(record) => record
                .fields
                .iter()
                .map(|f| {
                    let mut ty = f.ty.clone();
                    // A null struct is a row of nulls.
                    ty.optional |= element.optional;
                    (f.name.clone(), ty)
                })
                .collect(),
            _ => vec![("value".to_string(), element.clone())],
        };
        if columns.is_empty() {
            return Err(PackageError::new("a struct with no fields has no columns"));
        }
        Ok(ResultShape {
            element,
            list,
            columns,
            written: 0,
        })
    }

    /// The cells of one of the rows a writer is given. An error value in place
    /// of a row or cell ends the write, naming where.
    pub fn cells(&mut self, row: Value) -> Result<Vec<Value>> {
        self.written += 1;
        let number = self.written;
        let failed = |column: &str, message: &str| {
            let at = if self.list {
                format!("row {number}, column '{column}'")
            } else {
                format!("column '{column}'")
            };
            PackageError::new(format!("{at}: {message}"))
        };
        let cells = match (&self.element.kind, row) {
            (_, Value::Error(message)) => return Err(failed("*", &message)),
            (Kind::Struct(_), Value::Struct(values)) => values,
            (Kind::Struct(_), Value::Null) => vec![Value::Null; self.columns.len()],
            (_, value) => vec![value],
        };
        for ((name, _), cell) in self.columns.iter().zip(&cells) {
            if let Value::Error(message) = cell {
                return Err(failed(name, message));
            }
        }
        Ok(cells)
    }

    pub fn written(&self) -> u64 {
        self.written
    }
}
