//! The one error of a session: what went wrong, and where in which text.

use std::fmt;

use crate::error::{ErrorKind as QueryErrorKind, ExecutionError, NqlError};
use crate::package::{Cause, PackageError};
use crate::syntax::error_format::format_snippets;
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
    /// Another place it is about.
    pub also: Option<Box<Span>>,
    /// What one who tries again is to know.
    pub cause: Option<Cause>,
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
            also: None,
            cause: None,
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
            also: error.also,
            cause: None,
        }
    }

    /// The text with the places of the error underlined, where there are any.
    pub fn snippet(&self) -> Option<String> {
        let (span, source) = (self.span?, self.source.as_ref()?);
        let also = self.also.as_deref().copied();
        let spans: Vec<Span> = also.into_iter().chain([span]).collect();
        Some(format_snippets(&spans, source))
    }

    /// The message, and the text with its places underlined.
    pub fn report(&self) -> String {
        let mut report = self.message.clone();
        if let Some(note) = &self.note {
            report = format!("{report}\n{note}");
        }
        match self.snippet() {
            Some(snippet) => format!("{report}\n\n{snippet}"),
            None => report,
        }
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
        let cause = error.cause();
        let mut found = Error::new(ErrorKind::Package, error.0);
        found.cause = cause;
        found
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

/// A refusal to go on from what is saved, which starting over ends.
pub(super) fn start_over(message: impl Into<String>) -> Error {
    let mut error = session_error(message);
    error.cause = Some(Cause::StartOver);
    error
}
