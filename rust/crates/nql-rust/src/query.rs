//! Queries over a [`Session`], into Rust values. The result's type is checked
//! against the Rust type when the query is prepared, before any row is read.

use std::fmt;

use nql::package::PackageError;
use nql::session::{self, ErrorKind, Prepared, Session};
use nql::syntax::span::Span;

use crate::{check, Nql, NqlType, Plan};

/// A query that did not give its result. Printed, also by `{:?}` and so by a
/// `main` that returns it, it shows where in the query it is.
pub struct Error(pub session::Error);

impl Error {
    pub fn kind(&self) -> ErrorKind {
        self.0.kind
    }

    /// The message alone, without the query.
    pub fn message(&self) -> &str {
        &self.0.message
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0.report())
    }
}

impl fmt::Debug for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl std::error::Error for Error {}

impl From<session::Error> for Error {
    fn from(error: session::Error) -> Error {
        Error(error)
    }
}

impl From<PackageError> for Error {
    fn from(error: PackageError) -> Error {
        Error(error.into())
    }
}

/// A session that knows the `rust` types, so that a query can cast to them.
/// For enums, `Session::new().with(nql_rust::package().with_enum::<Status>())`.
pub fn session() -> Session {
    Session::new().with(crate::package())
}

/// A query prepared once, for results of type `T`, and run any number of times.
pub struct Query<T> {
    prepared: Prepared,
    plan: Plan<T>,
}

impl<T: Nql> Query<T> {
    pub fn new(session: &Session, text: &str) -> Result<Query<T>, Error> {
        let prepared = session.prepare(text)?;
        let plan = check::<T>(prepared.ty()).map_err(|mismatch| {
            let whole = Span::new(0, text.chars().count());
            Error(session::Error {
                kind: ErrorKind::Annotation,
                span: Some(prepared.field_span(&mismatch.field).unwrap_or(whole)),
                message: mismatch.to_string(),
                source: Some(text.to_string()),
                names: Vec::new(),
                note: None,
            })
        })?;
        Ok(Query { prepared, plan })
    }

    pub fn run(&self) -> Result<T, Error> {
        let value = self.prepared.run()?;
        self.plan
            .read(value)
            .map_err(|error| Error(session::Error::new(ErrorKind::Execution, error.0)))
    }

    /// The type NQL gave the result.
    pub fn ty(&self) -> &NqlType {
        self.prepared.ty()
    }

    pub fn explain(&self) -> String {
        self.prepared.explain()
    }
}

/// The rows of a query whose result is a list.
pub fn query<T: Nql>(session: &Session, text: &str) -> Result<Vec<T>, Error> {
    query_one(session, text)
}

/// The one value a query gives.
pub fn query_one<T: Nql>(session: &Session, text: &str) -> Result<T, Error> {
    Query::new(session, text)?.run()
}

/// [`query`], [`query_one`] and [`Query::new`] as methods of a session.
pub trait SessionExt {
    fn query<T: Nql>(&self, text: &str) -> Result<Vec<T>, Error>;

    fn query_one<T: Nql>(&self, text: &str) -> Result<T, Error>;

    /// Prepares a query for results of type `T`: `Vec<Row>` for a list.
    fn prepare_as<T: Nql>(&self, text: &str) -> Result<Query<T>, Error>;
}

impl SessionExt for Session {
    fn query<T: Nql>(&self, text: &str) -> Result<Vec<T>, Error> {
        query(self, text)
    }

    fn query_one<T: Nql>(&self, text: &str) -> Result<T, Error> {
        query_one(self, text)
    }

    fn prepare_as<T: Nql>(&self, text: &str) -> Result<Query<T>, Error> {
        Query::new(self, text)
    }
}
