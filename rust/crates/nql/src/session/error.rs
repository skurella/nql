//! The one error of a session: what went wrong, and where in which text.

use std::fmt;

use crate::error::{ErrorKind as QueryErrorKind, ExecutionError, NqlError};
use crate::package::PackageError;
use crate::syntax::error_format::format_snippet;
use crate::syntax::span::Span;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    Parse,
    Annotation,
    Unsupported,
    /// While running: an error value the result holds, or a read that failed.
    Execution,
    /// A package could not open, read or write.
    Package,
    /// What the session was told is wrong: an unknown package, a bad relation.
    Session,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    pub kind: ErrorKind,
    pub message: String,
    /// Where in `source` it is, for a parse or type error.
    pub span: Option<Span>,
    pub source: Option<String>,
    /// Where a name was not found, those that are there.
    pub names: Box<[String]>,
    pub note: Option<Box<str>>,
}

impl Error {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Error {
        Error {
            kind,
            message: message.into(),
            span: None,
            source: None,
            names: Box::default(),
            note: None,
        }
    }

    /// An error in the query or definition `source`.
    pub fn of_query(error: NqlError, source: &str) -> Error {
        let kind = match error.kind {
            QueryErrorKind::Parse => ErrorKind::Parse,
            QueryErrorKind::Annotation => ErrorKind::Annotation,
            QueryErrorKind::Unsupported => ErrorKind::Unsupported,
        };
        Error {
            kind,
            message: error.message,
            span: Some(error.span),
            source: Some(source.to_string()),
            names: error.names.into(),
            note: error.note.map(Into::into),
        }
    }

    /// The message, and the text with the span underlined where there is one.
    pub fn report(&self) -> String {
        let mut report = self.message.clone();
        if let Some(note) = &self.note {
            report = format!("{report}\n{note}");
        }
        if let (Some(span), Some(source)) = (&self.span, &self.source) {
            report = format!("{report}\n\n{}", format_snippet(*span, source));
        }
        report
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Error {}

impl From<PackageError> for Error {
    fn from(error: PackageError) -> Error {
        Error::new(ErrorKind::Package, error.0)
    }
}

impl From<ExecutionError> for Error {
    fn from(error: ExecutionError) -> Error {
        Error::new(ErrorKind::Execution, error.0)
    }
}

pub(super) fn session_error(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::Session, message)
}
