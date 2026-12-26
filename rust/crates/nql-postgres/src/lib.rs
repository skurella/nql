//! Postgres databases as sources and as places to write to, over the sync
//! `postgres` crate. Connections are not encrypted.

mod decode;
mod read;
mod types;
mod write;

use nql::package::prelude::*;
use serde::Deserialize;

/// The `postgres` package.
pub fn package() -> Postgres {
    Postgres
}

pub struct Postgres;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OpenOptions {
    location: Option<String>,
    url: Option<String>,
    schema: Option<String>,
}

fn url(location: Option<String>, url: Option<String>) -> Result<String> {
    match (location, url) {
        (Some(one), None) | (None, Some(one)) => Ok(one),
        _ => Err(PackageError::new("postgres takes a location or a url")),
    }
}

/// The server's own message, which the crate's `Display` leaves out.
fn message(error: postgres::Error) -> String {
    if let Some(db) = error.as_db_error() {
        return db.message().to_string();
    }
    match std::error::Error::source(&error) {
        Some(source) => format!("{error}: {source}"),
        None => error.to_string(),
    }
}

fn connect(url: &str) -> Result<postgres::Client> {
    // The url may hold a password, so no message repeats it.
    postgres::Client::connect(url, postgres::NoTls)
        .map_err(|e| PackageError(format!("connecting to Postgres: {}", message(e))))
}

impl Package for Postgres {
    fn manifest(&self) -> Manifest {
        Manifest::new("postgres", "Postgres databases")
            .schemes(&["postgres", "postgresql"])
            .option("location", "postgres://user@host:port/database")
            .option("url", "the same, or `host=… user=… dbname=…`")
            .option("schema", "the schema (public)")
            .option("table", "writing: the table")
            .option("mode", "writing: create (the default), append or replace")
            .writes()
    }

    fn types(&self) -> Vec<PrimitiveType> {
        types::built_in()
    }

    fn type_named(&self, text: &str) -> Option<PrimitiveType> {
        types::named(text).or_else(|| self.types().into_iter().find(|t| t.name() == text))
    }

    fn open(&self, options: Options, _context: &Context) -> Result<Source> {
        let options: OpenOptions = options.parse()?;
        let url = url(options.location, options.url)?;
        let schema = options.schema.as_deref().unwrap_or("public");
        read::open(&url, schema)
    }

    fn create(&self, options: Options) -> Result<Box<dyn Writer>> {
        write::create(options)
    }
}
