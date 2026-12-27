//! Alignments: each marks where one list level of a value comes from, a
//! catalog entry or the operator that minted it.

use std::fmt;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

/// What an operator minted an alignment as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Minted {
    /// A filter's kept rows, or a flatten's concatenated list.
    Rows,
    /// A group's groups.
    Groups,
    /// One list per group: the group's rows.
    Value,
    /// The lists a list literal builds.
    Literal,
    /// The lists of an element picked out of a list, which keep their rows but
    /// no longer belong to the list's row they came from: `single`'s.
    Picked,
}

/// How an alignment was made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Origin {
    /// It belongs to a catalog entry, a table or a nested list field, named
    /// by its dotted path (`degrees.years`).
    CatalogEntry(String),
    /// An operator minted it. Which node did is found in the plan.
    Minted(Minted),
}

/// An alignment and its origin. A clone is the same alignment; two calls of
/// [`Alignment::new`] give different ones, whatever their origins.
#[derive(Clone)]
pub struct Alignment(Arc<Origin>);

impl Alignment {
    /// A new alignment, made as `origin` says.
    pub fn new(origin: Origin) -> Alignment {
        Alignment(Arc::new(origin))
    }

    /// How the alignment was made.
    pub fn origin(&self) -> &Origin {
        &self.0
    }
}

/// Alignments are the same when they are one object, not when their origins
/// are equal.
impl PartialEq for Alignment {
    fn eq(&self, other: &Alignment) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Alignment {}

/// Hashes the object, as `==` compares it. The order of a map keyed by
/// alignments follows addresses, so nothing iterates one.
impl Hash for Alignment {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state);
    }
}

/// The address and the origin, so that two alignments of one origin read
/// differently.
impl fmt::Debug for Alignment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Alignment({:p}, {:?})", Arc::as_ptr(&self.0), self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clone_is_the_same_alignment_and_a_new_one_is_not() {
        let origin = Origin::CatalogEntry("degrees.years".to_string());
        let alignment = Alignment::new(origin.clone());
        let other = Alignment::new(origin.clone());

        assert_eq!(alignment.clone(), alignment);
        assert_ne!(other, alignment);
        assert_eq!(other.origin(), &origin);
        assert_ne!(format!("{other:?}"), format!("{alignment:?}"));
    }
}
