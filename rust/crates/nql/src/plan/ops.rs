//! The operations of an `Apply` node: what the library computes once per row
//! from whole values, lists included (indexing, slicing, sorting, splitting).

pub use crate::types::order::Order;

use crate::plan::node::{NodeId, Plan};
use crate::types::cardinality::{prefix, same_cardinality};
use crate::types::ty::{cardinality_of, NqlType};

/// What an `Apply` node does with the values its arguments have in one row.
#[derive(Clone, Debug)]
pub enum Operation {
    /// `split(text, sep)`: the list of the parts.
    Split,
    /// `join(list, sep)`: the list's present elements, `sep` between them.
    Join,
    /// `xs[i]`, arguments the list and the index: the element, from the end
    /// where the index is negative, or null past either end.
    Index,
    /// The first element of the list, or null: what `xs[i]` becomes where the
    /// reader skips to it.
    First,
    /// `xs[a:b]`, arguments the list, then `a` and `b` where written.
    Slice { from: bool, to: bool },
    /// `sort`, arguments the list and its keys, one per element: the `by:`
    /// struct, or the list itself.
    Sort { keys: SortKeys },
    /// `desc(xs)` and `asc(xs)`: the list as it is, marked with a direction.
    Direct { descending: bool },
    /// `distinct(xs)`: each element once, in order of first occurrence.
    Distinct,
    /// `union(a, b)`, or `union_all(a, b)` with `all`.
    Union { all: bool },
    /// `windows(time, size, every)`: the starts of the windows that hold the
    /// time.
    Windows,
    /// `sessions(xs, at:, gap:)`, arguments the list and each element's time;
    /// the gap in seconds.
    Sessions { gap: i64 },
}

/// What an operation's list of times says of one of its arguments: every
/// element `e` has `e <= a[at] < e + a[size]`, and neither the first nor the
/// last element gets earlier as `a[at]` gets later.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Spread {
    pub at: usize,
    pub size: usize,
}

impl Operation {
    /// How the elements of the result lie about an argument, where they do.
    pub fn spread(&self) -> Option<Spread> {
        match self {
            Operation::Windows => Some(Spread { at: 0, size: 1 }),
            _ => None,
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            Operation::Split => "split",
            Operation::Join => "join",
            Operation::Index => "index",
            Operation::First => "first",
            Operation::Slice { .. } => "slice",
            Operation::Sort { .. } => "sort",
            Operation::Direct { descending: true } => "desc",
            Operation::Direct { descending: false } => "asc",
            Operation::Distinct => "distinct",
            Operation::Union { all: false } => "union",
            Operation::Union { all: true } => "union_all",
            Operation::Windows => "windows",
            Operation::Sessions { .. } => "sessions",
        }
    }
}

/// How the keys of a sort compare: the element itself, or the fields of the
/// `by:` struct one after another, each in its direction.
#[derive(Clone, Debug)]
pub enum SortKeys {
    Element(SortKey),
    Fields(Vec<SortKey>),
}

#[derive(Clone, Debug)]
pub struct SortKey {
    pub order: Order,
    pub descending: bool,
}

/// The arguments start with the same first `depth` axes.
pub fn check_apply(
    plan: &Plan,
    output_type: &NqlType,
    operation: &Operation,
    arguments: &[NodeId],
    depth: usize,
) {
    assert!(!arguments.is_empty(), "ApplyNode has no arguments");
    let output = cardinality_of(output_type);
    for argument in arguments {
        let cardinality = cardinality_of(plan.ty(*argument));
        // A direction changes nothing, so `depth` is 0 there.
        assert!(
            same_cardinality(prefix(&cardinality, depth), prefix(&output, depth)),
            "ApplyNode {} argument at {cardinality:?} does not start with its context",
            operation.name()
        );
    }
}
