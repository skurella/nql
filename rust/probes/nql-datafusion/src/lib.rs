//! The package `datafusion`: Parquet files as tables, whose reader runs a
//! `Request` in DataFusion, through its DataFrame and `Expr` API.
//!
//! A request is taken `Exactly` or not at all: whatever DataFusion would do
//! differently from NQL in memory is either rewritten (NaN, -0.0, integer
//! sums, order with ties) or refused (float sums, `min` and `max`).

mod expr;
pub mod position;
mod run;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use nql::package::prelude::*;
use nql::package::{list, path_of, record};

pub use run::Engine;

pub fn package() -> DataFusion {
    DataFusion
}

/// The `datafusion` package.
pub struct DataFusion;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct OpenOptions {
    location: String,
}

impl Package for DataFusion {
    fn manifest(&self) -> Manifest {
        Manifest::new("datafusion", "Parquet files as tables, run in DataFusion")
            .option("location", "a file (one table), or a directory of them")
    }

    fn open(&self, options: Options, context: &Context) -> Result<Source> {
        let OpenOptions { location } = options.parse()?;
        let engine = Arc::new(Engine::new()?);
        let path = path_of(&location);
        if !path.is_dir() {
            return table(&engine, &path, context);
        }
        // A database: one struct, with a link for each table of the directory.
        let mut entries: Vec<PathBuf> = std::fs::read_dir(&path)?
            .map(|entry| Ok(entry?.path()))
            .collect::<std::io::Result<_>>()?;
        entries.sort();
        let root = record("database", Vec::new());
        for entry in entries {
            let parquet = entry.extension().is_some_and(|e| e == "parquet");
            if !parquet && !entry.is_dir() {
                continue;
            }
            let name = entry.file_stem().expect("a name").to_string_lossy();
            let target = table(&engine, &entry, context)?;
            root.relate(&name, target.ty.clone(), &target, &[]);
        }
        Ok(Source::new(root.ty(), Database))
    }
}

struct Database;

impl Reader for Database {
    fn read(&self, _keys: &[Key], _request: &Request, _run: &Run) -> Result<Batches> {
        Ok(Batches::of_value(Value::Struct(Vec::new())))
    }

    fn describe(&self, _request: &Request) -> String {
        "a directory".to_string()
    }
}

/// One table: a Parquet file, or a directory of files of one schema.
pub fn open_table(path: &str) -> Result<Source> {
    table(&Arc::new(Engine::new()?), &path_of(path), &Context::none())
}

/// A column's type as the standard type that holds its values the same way:
/// the session has no operators on a package's own types yet.
fn standard(ty: &NqlType) -> NqlType {
    let kind = match &ty.kind {
        Kind::Primitive(p) => {
            let name = match p.domain() {
                Domain::Integer { max, .. } if *max <= i128::from(i64::MAX) => "int",
                Domain::Float { .. } => "float",
                Domain::Text { .. } => "text",
                Domain::Decimal { .. } => "decimal",
                Domain::Date => "date",
                Domain::Timestamp { .. } => "timestamp",
                Domain::Bool => "bool",
                _ => return ty.clone(),
            };
            Kind::Primitive(PrimitiveType::new(name))
        }
        _ => return ty.clone(),
    };
    NqlType {
        kind,
        optional: ty.optional,
    }
}

/// `source`, a list of records, with standard column types, as a record `name`.
pub fn with_standard_types(name: &str, source: &Source) -> Result<NqlType> {
    let Kind::List(rows) = &source.ty.kind else {
        return Err(PackageError(format!("{name}: not a table")));
    };
    let Kind::Struct(row) = &rows.item.kind else {
        return Err(PackageError(format!("{name}: rows are not structs")));
    };
    let fields = row
        .fields
        .iter()
        .map(|f| field(&f.name, standard(&f.ty)))
        .collect();
    Ok(list(record(name, fields).ty()))
}

/// A file, or a directory of files of one schema, as a list of rows.
fn table(engine: &Arc<Engine>, path: &Path, context: &Context) -> Result<Source> {
    let text = path.display().to_string();
    // The type, and the whole reads, are the `parquet` package's.
    let files = nql_arrow::parquet().open(Options::at(&text), context)?;
    let name = path.file_stem().expect("a name").to_string_lossy();
    let ty = with_standard_types(&name, &files)?;
    let Kind::List(rows) = &ty.kind else {
        unreachable!("a list");
    };
    let reader = run::TableReader::new(engine.clone(), path, (*rows.item).clone(), files.reader)?;
    Ok(Source::new(ty.clone(), reader))
}
