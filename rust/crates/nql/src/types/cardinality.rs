//! Alignments and cardinalities (docs/implementation/cardinality.md).

use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};

/// What an operator minted an alignment as.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Minted {
    /// A filter's kept rows, a flatten's concatenated list.
    Rows,
    /// A group's groups.
    Groups,
    /// One list per group: the group's rows.
    Value,
    /// The lists a list literal builds.
    Literal,
    /// The lists of an element picked out of a list, which keep their rows
    /// but no longer belong to the list's row they came from: `single`'s.
    Picked,
    /// The lists taken out of a `dynamic` value: a step's elements, a cast's
    /// lists, an object's entries.
    Dynamic,
}

/// How an alignment was made: by the catalog (the entry's dotted path), or
/// minted by an operator.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Origin {
    Catalog(String),
    Minted(Minted),
}

static NEXT_ALIGNMENT_ID: AtomicU64 = AtomicU64::new(1);

/// An alignment (docs/implementation/alignments.md): an identity token.
/// Equality and hashing are by `id` only.
#[derive(Clone, Debug)]
pub struct Alignment {
    pub id: u64,
    pub origin: Origin,
}

impl Alignment {
    /// A fresh alignment with the given origin.
    pub fn new(origin: Origin) -> Alignment {
        Alignment {
            id: NEXT_ALIGNMENT_ID.fetch_add(1, Ordering::Relaxed),
            origin,
        }
    }

    /// A fresh alignment minted as `origin`.
    pub fn minted(origin: Minted) -> Alignment {
        Alignment::new(Origin::Minted(origin))
    }

    /// A fresh alignment of the catalog entry at `path`.
    pub fn catalog(path: &str) -> Alignment {
        Alignment::new(Origin::Catalog(path.to_string()))
    }

    /// How it was minted, if it was minted.
    pub fn minted_as(&self) -> Option<Minted> {
        match self.origin {
            Origin::Minted(m) => Some(m),
            Origin::Catalog(_) => None,
        }
    }
}

impl PartialEq for Alignment {
    fn eq(&self, other: &Alignment) -> bool {
        self.id == other.id
    }
}

impl Eq for Alignment {}

impl Hash for Alignment {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.id.hash(state);
    }
}

/// One position in a cardinality: the alignment of the lists at that level,
/// and whether such a list may be null (`optional`).
#[derive(Clone, Debug, PartialEq)]
pub struct Axis {
    pub alignment: Alignment,
    pub optional: bool,
}

impl Axis {
    pub fn new(alignment: Alignment, optional: bool) -> Axis {
        Axis {
            alignment,
            optional,
        }
    }
}

pub type Cardinality = Vec<Axis>;

/// The first `n` axes of `c`, or all of them if it is shorter (as Python's
/// `c[:n]`).
pub fn prefix(c: &[Axis], n: usize) -> &[Axis] {
    &c[..n.min(c.len())]
}

/// The axes of `c` from `n` on, none if it is shorter (as Python's `c[n:]`).
pub fn suffix(c: &[Axis], n: usize) -> &[Axis] {
    c.get(n..).unwrap_or(&[])
}

pub fn same_alignment(a: &Alignment, b: &Alignment) -> bool {
    a == b
}

/// Whether `a` and `b` are the same axis.
pub fn same_axis(a: &Axis, b: &Axis) -> bool {
    same_axis_with(a, b, true, true)
}

/// Whether `a` and `b` are the same axis. Without `alignments`, their
/// alignments may differ; without `optional`, so may whether a list there
/// may be null.
pub fn same_axis_with(a: &Axis, b: &Axis, alignments: bool, optional: bool) -> bool {
    let alignment_differs = alignments && !same_alignment(&a.alignment, &b.alignment);
    let optional_differs = optional && a.optional != b.optional;
    !(alignment_differs || optional_differs)
}

pub fn same_cardinality(a: &[Axis], b: &[Axis]) -> bool {
    same_cardinality_with(a, b, true, true)
}

/// Whether `a` and `b` have as many axes, each the same as `same_axis_with`
/// compares them.
pub fn same_cardinality_with(a: &[Axis], b: &[Axis], alignments: bool, optional: bool) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(x, y)| same_axis_with(x, y, alignments, optional))
}

/// Whether an axis of `cardinality` has `alignment`.
pub fn has_alignment(cardinality: &[Axis], alignment: &Alignment) -> bool {
    cardinality
        .iter()
        .any(|axis| same_alignment(&axis.alignment, alignment))
}
