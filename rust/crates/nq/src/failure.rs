//! How `nq` fails: what to print on standard error, and the exit code.

use nql::package::Cause;
use nql::session::{Error, ErrorKind};

/// 1: a source or a sink failed. 2: the query (or the command line) is wrong.
/// 3: the query failed while running.
pub const SOURCE: u8 = 1;
pub const WRONG: u8 = 2;
pub const RUNNING: u8 = 3;

#[derive(Debug)]
pub struct Failure {
    pub code: u8,
    /// Printed after `error: `; empty: nothing is printed.
    pub message: String,
    /// What one who tries again is to know.
    pub cause: Option<Cause>,
}

pub type Result<T> = std::result::Result<T, Failure>;

impl Failure {
    pub fn source(message: impl Into<String>) -> Failure {
        Failure {
            code: SOURCE,
            message: message.into(),
            cause: None,
        }
    }

    pub fn wrong(message: impl Into<String>) -> Failure {
        Failure {
            code: WRONG,
            message: message.into(),
            cause: None,
        }
    }

    /// This failure, known to be of `cause`.
    pub fn because(mut self, cause: Cause) -> Failure {
        self.cause = Some(cause);
        self
    }

    pub fn code_of(error: &Error) -> u8 {
        match error.kind {
            ErrorKind::Parse | ErrorKind::Annotation | ErrorKind::Unsupported => WRONG,
            ErrorKind::Execution => RUNNING,
            ErrorKind::Package | ErrorKind::Session => SOURCE,
        }
    }
}

impl From<Error> for Failure {
    fn from(error: Error) -> Failure {
        Failure {
            code: Failure::code_of(&error),
            message: error.report(),
            cause: error.cause,
        }
    }
}

impl From<nql::package::PackageError> for Failure {
    fn from(error: nql::package::PackageError) -> Failure {
        let cause = error.cause();
        let mut failure = Failure::source(error.0);
        failure.cause = cause;
        failure
    }
}

/// Writing to standard output failed. A closed pipe, as `| head` leaves, is
/// the normal end.
impl From<std::io::Error> for Failure {
    fn from(error: std::io::Error) -> Failure {
        if error.kind() == std::io::ErrorKind::BrokenPipe {
            return Failure {
                code: 0,
                message: String::new(),
                cause: None,
            };
        }
        Failure::source(format!("writing standard output: {error}"))
    }
}
