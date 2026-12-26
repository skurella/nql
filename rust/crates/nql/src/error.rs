use std::fmt;

use crate::syntax::span::Span;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    Parse,
    Annotation,
    Unsupported,
}

/// An error in the user's query, with the source span it concerns.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NqlError {
    pub kind: ErrorKind,
    pub message: String,
    pub span: Span,
    /// Where a name was not found, those that are there.
    pub names: Vec<String>,
    /// Another place the error is about, such as the first of two fields.
    pub also: Option<Box<Span>>,
    /// A fact that goes with the message, such as the types it is about.
    pub note: Option<String>,
}

impl NqlError {
    pub fn new(kind: ErrorKind, message: impl Into<String>, span: Span) -> NqlError {
        NqlError {
            kind,
            message: message.into(),
            span,
            names: Vec::new(),
            note: None,
            also: None,
        }
    }

    pub fn with_names(mut self, names: Vec<String>) -> NqlError {
        self.names = names;
        self
    }

    pub fn with_also(mut self, span: Option<Span>) -> NqlError {
        self.also = span.map(Box::new);
        self
    }

    pub fn with_note(mut self, note: String) -> NqlError {
        self.note = Some(note);
        self
    }
}

impl fmt::Display for NqlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for NqlError {}

/// An error while running a plan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExecutionError(pub String);

impl fmt::Display for ExecutionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ExecutionError {}

/// The error of a `group` whose input is not longer than the enclosing
/// context `context`; inside a row, a value at exactly the context is one
/// value per row. `sibling` is the input's name where it is a field written
/// before this one, which is that and not what else has the name.
pub fn singleton_message(
    construct: &str,
    context: &[crate::types::cardinality::Axis],
    sibling: Option<String>,
) -> String {
    let mut message = format!("{construct} requires a non-singleton input");
    match sibling {
        Some(sibling) => message.push_str(&shadowing(&sibling)),
        None if !context.is_empty() => {
            message.push_str("; this is a single value per enclosing row");
        }
        None => {}
    }
    message
}

/// What an error says of an input that is a field written before it.
pub fn shadowing(sibling: &str) -> String {
    format!("; '{sibling}' is the field written before it here, one value and not a list")
}
