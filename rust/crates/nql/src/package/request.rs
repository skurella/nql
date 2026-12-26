//! What a read is asked to do beyond giving every row whole.

use std::fmt;
use std::sync::Arc;

use crate::types::element::PrimitiveType;
use crate::types::value::Value;

/// What the plan asks of one read, done in this order, for each key by itself.
/// An empty request asks for every row whole.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Request {
    /// The fields that a key holds the values of: a relational link reads its
    /// target's rows `by` these. Empty for a source read whole, and for a reader
    /// made for one link, which knows what its keys are.
    pub by: Vec<String>,
    /// Conditions that must all be `true`.
    pub filter: Vec<RowExpr>,
    pub order: Vec<(RowExpr, Direction)>,
    pub limit: Option<Limit>,
    /// One row per key, of these aggregates, in place of its rows. A key with no
    /// rows may be left out: the session fills it in.
    pub aggregate: Option<Vec<Aggregation>>,
    /// The stored fields the plan uses. Every row keeps its type's shape; the
    /// fields not named here may be null.
    pub fields: Option<Vec<String>>,
}

impl Request {
    pub fn is_empty(&self) -> bool {
        *self == Request::default()
    }

    /// Whether the plan uses the field `name`.
    pub fn uses(&self, name: &str) -> bool {
        self.fields
            .as_ref()
            .is_none_or(|fields| fields.iter().any(|f| f == name))
    }
}

/// How much of a request a reader does itself: one verdict for the whole
/// request. The planner asks with the filter alone first, then with what comes
/// after it added.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Accept {
    /// None of it: the plan does it.
    No,
    /// It gives at least the rows the filter keeps, perhaps more, as a file
    /// whose parts are skipped by their statistics does: the plan filters
    /// again. Nothing that depends on which rows the filter keeps is pushed
    /// after that (an order, a limit, an aggregate: the plan does them), so a
    /// reader answers `AtLeast` only where the request holds none of them, and
    /// otherwise `No`. `fields` may still be added.
    AtLeast,
    /// All of it.
    Exactly,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Ascending,
    Descending,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limit {
    pub skip: u64,
    /// None: all that are left.
    pub take: Option<u64>,
}

/// `sum(total)`: the function's name, and what it folds, None for `count`.
#[derive(Clone, Debug, PartialEq)]
pub struct Aggregation {
    pub name: String,
    pub function: Arc<str>,
    pub operand: Option<RowExpr>,
    pub ty: PrimitiveType,
    /// What it gives of no rows: 0 for `count` and `sum`, null for `min`.
    pub empty: Value,
}

/// An expression over one row, made from the plan, in NQL's own function names.
#[derive(Clone, Debug, PartialEq)]
pub enum RowExpr {
    Field(String, PrimitiveType),
    Literal(Value, PrimitiveType),
    /// `>`, `and`, `starts_with`, …, and the type it gives.
    Call(Arc<str>, Vec<RowExpr>, PrimitiveType),
}

impl RowExpr {
    pub fn ty(&self) -> &PrimitiveType {
        match self {
            RowExpr::Field(_, ty) | RowExpr::Literal(_, ty) | RowExpr::Call(_, _, ty) => ty,
        }
    }

    /// The fields it reads.
    pub fn fields(&self) -> Vec<&str> {
        match self {
            RowExpr::Field(name, _) => vec![name],
            RowExpr::Literal(..) => Vec::new(),
            RowExpr::Call(_, arguments, _) => arguments.iter().flat_map(RowExpr::fields).collect(),
        }
    }
}

impl fmt::Display for RowExpr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RowExpr::Field(name, _) => f.write_str(name),
            RowExpr::Literal(value, _) => f.write_str(&crate::types::value::format_literal(value)),
            RowExpr::Call(name, arguments, _) => match arguments.as_slice() {
                [left, right] if !name.starts_with(char::is_alphabetic) => {
                    write!(f, "({left} {name} {right})")
                }
                [left, right] if matches!(&**name, "and" | "or" | "??") => {
                    write!(f, "({left} {name} {right})")
                }
                arguments => {
                    write!(f, "{name}(")?;
                    for (i, argument) in arguments.iter().enumerate() {
                        if i > 0 {
                            f.write_str(", ")?;
                        }
                        write!(f, "{argument}")?;
                    }
                    f.write_str(")")
                }
            },
        }
    }
}
