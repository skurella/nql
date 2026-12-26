//! NQL as a database server: Postgres clients (psql, psycopg, JDBC, BI tools)
//! send NQL queries over the Postgres protocol, version 3, and get rows. An
//! optional HTTP endpoint answers `POST /query` and `GET /schema`.
//!
//! ```no_run
//! # use std::sync::Arc;
//! let session = Arc::new(nql::session::Session::new());
//! let server = nql_serve::serve(session, nql_serve::ServeOptions::default())?;
//! server.run(); // psql -h localhost -p 5433 -c '[1, 2, 3]'
//! # Ok::<(), nql_serve::Error>(())
//! ```
//!
//! # What a query gives
//!
//! | Result | Rows | Columns |
//! | --- | --- | --- |
//! | a list of structs | one per element | one per field |
//! | a list of anything else | one per element | `value` |
//! | a struct | one | one per field |
//! | a `dynamic` value | one per element if it is a list, else one | `value` |
//! | a scalar | one | `value` |
//!
//! Lists, structs and `dynamic` values in a column are `jsonb`. Links are not
//! columns: a query names what it follows.
//!
//! # Limits
//!
//! * One query per message; NQL has no parameters (`$1`).
//! * Authentication: trust, on loopback only, or SCRAM-SHA-256 with one
//!   password for any user name. No TLS: a password-protected server on a
//!   network sends its rows in the clear.
//! * `SET`, `BEGIN`, `COMMIT`, `SHOW`, `SELECT version()` and the like get fixed
//!   answers, and there are no transactions: each query reads the sources anew.
//! * Of the catalog, psql's `\dt`, `\d` and `\d name` are answered, and plain
//!   queries of `information_schema.tables` and `.columns`.
//! * A client that does not finish its startup or request, or takes nothing of
//!   a result, for [`ServeOptions::client_timeout`] is dropped.

mod catalog;
mod columns;
mod compat;
mod connection;
mod cursor;
mod encode;
mod http;
mod protocol;
mod scram;
mod server;
mod socket;

pub use server::{serve, Error, ServeOptions, Server, ShutdownHandle};
