//! The alignments in a type (docs/implementation/alignments.md).

use std::collections::HashMap;

use super::cardinality::{Alignment, Minted};
use super::ty::{cardinality_of, element_of, wrap, NqlType};
use super::walk::{rewrite, walk_leave};

/// Every alignment in `ty`: its axes', then those of its struct fields'
/// types, recursively.
pub fn alignments_of(ty: &NqlType) -> Vec<Alignment> {
    walk_leave(ty, |here: &NqlType, fields: Vec<Vec<Alignment>>| {
        let mut out: Vec<Alignment> = cardinality_of(here)
            .into_iter()
            .map(|a| a.alignment)
            .collect();
        out.extend(fields.into_iter().flatten());
        out
    })
}

/// The first list on each path into `ty`, in field order: `ty` itself when
/// it is a list, otherwise those of its struct fields' types, through struct
/// fields that are not lists. The lists inside a first list are not first
/// lists.
pub fn first_lists(ty: &NqlType) -> Vec<NqlType> {
    walk_leave(ty, |here: &NqlType, fields: Vec<Vec<NqlType>>| {
        if cardinality_of(here).is_empty() {
            // Not a list: its first lists are those its fields hold.
            fields.into_iter().flatten().collect()
        } else {
            // A list: it is the first list on its path.
            vec![here.clone()]
        }
    })
}

/// `ty` with a fresh alignment, minted as `origin`, for each of its first
/// lists (`first_lists`): one per alignment those lists had, so first lists
/// that shared an alignment share the fresh one, and others get different
/// ones. What is inside a first list keeps its alignments.
pub fn with_fresh_first_lists(ty: &NqlType, origin: Minted) -> NqlType {
    let mut fresh: HashMap<Alignment, Alignment> = HashMap::new();
    rewrite(ty, &mut |here: &NqlType| {
        let mut cardinality = cardinality_of(here);
        // Not a list: rebuilt from its fields.
        let first = cardinality.first_mut()?;
        // A first list: a fresh alignment, one per alignment it had.
        first.alignment = fresh
            .entry(first.alignment.clone())
            .or_insert_with(|| Alignment::minted(origin))
            .clone();
        Some(wrap(element_of(here).clone(), &cardinality))
    })
}
