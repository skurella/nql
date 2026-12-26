//! What a read is asked to do beyond giving every row whole.

use crate::syntax::names::quoted;
use std::fmt;
use std::sync::Arc;

use crate::types::element::PrimitiveType;
use crate::types::value::Value;

/// What the plan asks of one read, done in this order, for each key by itself.
/// An empty request asks for every row whole.
///
/// **Errors.** A field may hold an error value (`Value::Error`), where the data
/// is not of the column's type. It is an error only where the result needs it:
///
/// - a filter over such a field is that error, for the whole list of the key:
///   a reader that filters keeps the rows whose filtered fields hold errors
///   and answers `AtLeast`, so that the plan sees them;
/// - a sort by such a key is that error: a reader accepts an order only by
///   fields that hold none;
/// - an aggregate over one is that error (`count` counts it as any row; `any`
///   and `all` are decided by a deciding element all the same): a reader that
///   aggregates gives the `Value::Error` in the aggregate's place.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Request {
    /// The fields that a key holds the values of: a relational link reads its
    /// target's rows `by` these. Empty for a source read whole, and for a reader
    /// made for one link, which knows what its keys are.
    pub by: Vec<String>,
    /// Conditions that must all be `true`: a row where one is false or null is
    /// left out.
    pub filter: Vec<RowExpr>,
    /// The order of the rows: by the first expression, equals by the next. NQL's
    /// order of values: numbers by magnitude, NaN after every float and equal
    /// to itself, `-0.0` equal to `0.0`; text by code point, whatever the
    /// source's collation; `false` before `true`; an enum as it is declared.
    /// Nulls are last ascending and first descending. Rows with equal keys
    /// keep the order they have without the order.
    pub order: Vec<(RowExpr, Direction)>,
    /// The rows taken, after the filter and the order, of each key.
    pub limit: Option<Limit>,
    /// One row per key, of these aggregates, in place of its rows, over the
    /// rows left by the filter and the limit: a struct of one value for each
    /// aggregate, in this order. A key with no rows may be left out: the
    /// session fills it in with each aggregate's `empty`.
    pub aggregate: Option<Vec<Aggregation>>,
    /// The stored fields the plan uses. Every row keeps its type's shape; the
    /// fields not named here may be null.
    pub fields: Option<Vec<String>>,
}

impl Request {
    pub fn is_empty(&self) -> bool {
        *self == Request::default()
    }

    /// Whether it asks for nothing but `parts`: what a reader's `accept`
    /// takes it by.
    pub fn asks_only(&self, parts: &[Part]) -> bool {
        let asked = [
            (Part::By, !self.by.is_empty()),
            (Part::Filter, !self.filter.is_empty()),
            (Part::Order, !self.order.is_empty()),
            (Part::Limit, self.limit.is_some()),
            (Part::Aggregate, self.aggregate.is_some()),
            (Part::Fields, self.fields.is_some()),
        ];
        asked
            .iter()
            .all(|(part, present)| !present || parts.contains(part))
    }

    /// The rows of one key that the limit takes: all of them without one.
    pub fn limited<I: IntoIterator>(&self, rows: I) -> impl Iterator<Item = I::Item> {
        let limit = self.limit.unwrap_or(Limit {
            skip: 0,
            take: None,
        });
        limit.apply(rows)
    }

    /// Whether the plan uses the field `name`.
    pub fn uses(&self, name: &str) -> bool {
        self.fields
            .as_ref()
            .is_none_or(|fields| fields.iter().any(|f| f == name))
    }
}

/// A part of a `Request`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    By,
    Filter,
    Order,
    Limit,
    Aggregate,
    Fields,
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

impl Limit {
    /// The rows of one key that it takes.
    pub fn apply<I: IntoIterator>(self, rows: I) -> impl Iterator<Item = I::Item> {
        let count = |n: u64| usize::try_from(n).unwrap_or(usize::MAX);
        let take = self.take.map_or(usize::MAX, count);
        rows.into_iter().skip(count(self.skip)).take(take)
    }
}

/// `sum(total)`: the function's name, and what it folds, None for `count`.
///
/// `count` counts rows, those with a null or an error value in the operand
/// included. Every other aggregate leaves nulls out, as SQL does: of no rows,
/// or of nulls alone, it gives `empty` (where SQL gives a null `sum`, 0). A
/// sum of integers is exact, and an error value where `ty` does not hold it. A
/// sum of decimals adds one at a time and rounds what does not fit 38 digits,
/// so accept one only where every sum fits; a sum of floats also adds one at a
/// time; `min` and `max` follow the order of values that `order` does, the
/// first of equals.
#[derive(Clone, Debug, PartialEq)]
pub struct Aggregation {
    pub name: String,
    pub function: Arc<str>,
    pub operand: Option<RowExpr>,
    /// The type of the result.
    pub ty: PrimitiveType,
    /// What it gives of no rows: 0 for `count` and `sum`, null for `min`.
    pub empty: Value,
}

/// An expression over one row, made from the plan, in NQL's own function names,
/// which mean what they do in NQL:
///
/// - a null operand gives null, except to `has_value`, which says whether there
///   is a value, and `??`, which gives its second operand for a null first;
/// - numbers of different types compare by value; a NaN is neither before,
///   after nor equal to anything (`!=` is true of it);
/// - text compares by code point; `starts_with` and `contains` too;
/// - but `and` and `or` take a null as unknown, as SQL does: `false and null`
///   is false and `true or null` is true.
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
            RowExpr::Field(name, _) => f.write_str(&quoted(name)),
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
