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

/// A file, or a directory of files of one schema, as a list of rows.
fn table(engine: &Arc<Engine>, path: &Path, context: &Context) -> Result<Source> {
    let text = path.display().to_string();
    // The type, and the whole reads, are the `parquet` package's.
    let files = nql_arrow::parquet().open(Options::at(&text), context)?;
    let Kind::List(rows) = &files.ty.kind else {
        return Err(PackageError(format!("{text}: not a table")));
    };
    let Kind::Struct(row) = &rows.item.kind else {
        return Err(PackageError(format!("{text}: rows are not structs")));
    };
    let name = path.file_stem().expect("a name").to_string_lossy();
    let row = record(&name, row.fields.clone()).ty();
    let reader = run::TableReader::new(engine.clone(), path, row.clone(), files.reader)?;
    Ok(Source::new(list(row), reader))
}
