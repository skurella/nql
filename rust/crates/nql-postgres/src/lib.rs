//! Postgres databases as sources and as places to write to, over the sync
//! `postgres` crate. Connections are not encrypted.

mod decode;
mod log;
mod read;
mod replica;
mod types;
mod write;

use nql::package::prelude::*;
use nql::package::Cause;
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
    slot: Option<String>,
    publication: Option<String>,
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
    // The url may hold a password, so no message repeats it, and none of what
    // could not be read in it.
    let config: postgres::Config = url.parse().map_err(|_| {
        PackageError::new("connecting to Postgres: the url or connection string cannot be read")
    })?;
    config.connect(postgres::NoTls).map_err(|error| {
        let place = place(&config);
        // Without a word of a server's own, none answered.
        let answered = error.code().is_some();
        let failed = PackageError::new(format!(
            "connecting to Postgres {place}: {}",
            message(error)
        ));
        match answered {
            true => failed,
            false => failed.because(Cause::Away),
        }
    })
}

/// The database and the server `config` names.
fn place(config: &postgres::Config) -> String {
    let name = config
        .get_dbname()
        .or(config.get_user())
        .unwrap_or_default();
    let ports = config.get_ports();
    let hosts: Vec<String> = config
        .get_hosts()
        .iter()
        .enumerate()
        .map(|(i, host)| {
            let port = ports.get(i).or(ports.first()).copied().unwrap_or(5432);
            match host {
                postgres::config::Host::Tcp(host) => format!("{host}:{port}"),
                postgres::config::Host::Unix(path) => format!("{}:{port}", path.display()),
            }
        })
        .collect();
    format!("database '{name}' on {}", hosts.join(", "))
}

impl Package for Postgres {
    fn manifest(&self) -> Manifest {
        Manifest::new("postgres", "Postgres databases")
            .schemes(&["postgres", "postgresql"])
            .option("location", "postgres://user@host:port/database")
            .option("url", "the same, or `host=… user=… dbname=…`")
            .option("schema", "the schema (public)")
            .option(
                "slot",
                "following: a permanent replication slot, to restart from; nq_… is made anew \
                 by a run without a position",
            )
            .option("publication", "following: the publication (nql)")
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
        types::built_in()
    }

    fn type_named(&self, text: &str) -> Option<PrimitiveType> {
        types::named(text).or_else(|| self.types().into_iter().find(|t| t.name() == text))
    }

    fn source_types(&self) -> Option<&str> {
        Some("a database's own types, such as enums, are known only in a query that names it")
    }

    fn open(&self, options: Options, context: &Context) -> Result<Source> {
        let options: OpenOptions = options.parse()?;
        let url = url(options.location, options.url)?;
        let schema = options.schema.as_deref().unwrap_or("public");
        let following = read::Following {
            slot: options.slot,
            publication: options.publication,
        };
        read::open(&url, schema, following, context.name)
    }

    fn create(&self, options: Options) -> Result<Box<dyn Writer>> {
        write::create(options)
    }

    fn keep(&self, options: Options) -> Result<Box<dyn Replica>> {
        replica::keep(options)
    }
}
