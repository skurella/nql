//! SQLite files as sources and as places to write to, over `rusqlite`.

mod functions;
mod read;
mod replica;
mod types;
mod write;

use std::path::PathBuf;

use nql::package::path_of;
use nql::package::prelude::*;
use serde::Deserialize;

/// The `sqlite` package.
pub fn package() -> Sqlite {
    Sqlite
}

pub struct Sqlite;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Location {
    location: Option<String>,
    path: Option<String>,
}

/// The file of `{location | path}`; `sqlite:` before a location is dropped.
fn file(location: Option<String>, path: Option<String>) -> Result<PathBuf> {
    let text = match (location, path) {
        (Some(location), None) => {
            let rest = location
                .strip_prefix("sqlite://")
                .or_else(|| location.strip_prefix("sqlite:"));
            rest.map(str::to_string).unwrap_or(location)
        }
        (None, Some(path)) => path,
        _ => return Err(PackageError::new("sqlite takes a location or a path")),
    };
    Ok(path_of(&text))
}

impl Package for Sqlite {
    fn manifest(&self) -> Manifest {
        Manifest::new("sqlite", "SQLite database files")
            .schemes(&["sqlite"])
            .extensions(&["sqlite", "sqlite3", "db"])
            .option("location", "the file, or sqlite:FILE")
            .option("path", "the file")
            .option("table", "writing: the table")
            .option("mode", "writing: create (the default), append or replace")
            .option("key", "keeping: the columns of a unique index")
            .option(
                "replace",
                "keeping: drop a table that is not nq's or has other columns",
            )
            .writes()
    }

    fn types(&self) -> Vec<PrimitiveType> {
        types::all()
    }

    fn type_named(&self, text: &str) -> Option<PrimitiveType> {
        types::named(text).or_else(|| self.types().into_iter().find(|t| t.name() == text))
    }

    fn open(&self, options: Options, _context: &Context) -> Result<Source> {
        let Location { location, path } = options.parse()?;
        read::open(&file(location, path)?)
    }

    fn create(&self, options: Options) -> Result<Box<dyn Writer>> {
        write::create(options)
    }

    fn keep(&self, options: Options) -> Result<Box<dyn Replica>> {
        replica::keep(options)
    }
}
