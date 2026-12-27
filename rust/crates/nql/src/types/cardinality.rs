//! Cardinalities: the axes of a type's outer list levels.

use crate::types::alignment::Alignment;

/// One position in a cardinality: the alignment of the lists at that level,
/// and whether such a list may be null.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Axis {
    /// The alignment of the lists at this level.
    pub alignment: Alignment,
    /// Whether a list at this level may be null.
    pub optional: bool,
}

/// The axes of a type's outer list levels, outermost first.
pub type Cardinality = Vec<Axis>;

/// Whether an axis of `cardinality` has `alignment`.
pub fn has_alignment(cardinality: &[Axis], alignment: &Alignment) -> bool {
    cardinality.iter().any(|axis| axis.alignment == *alignment)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::test_support::axis;

    #[test]
    fn cardinalities_are_equal_when_their_axes_are_by_position() {
        let (a, b) = (axis(), axis());

        assert_eq!([a.clone(), b.clone()], [a.clone(), b.clone()]);
        assert_ne!([a.clone(), b.clone()], [b.clone(), a.clone()]);
        assert_ne!(vec![a.clone()], vec![a.clone(), a.clone()]);
        assert_ne!(a, b);
    }

    #[test]
    fn axes_compare_whether_lists_may_be_null() {
        let present = axis();
        let optional = Axis {
            alignment: present.alignment.clone(),
            optional: true,
        };

        assert_ne!(present, optional);
    }

    #[test]
    fn a_cardinality_has_the_alignments_of_its_axes() {
        let (a, b) = (axis(), axis());

        assert!(has_alignment(std::slice::from_ref(&a), &a.alignment));
        assert!(!has_alignment(std::slice::from_ref(&a), &b.alignment));
        assert!(!has_alignment(&[], &a.alignment));
    }
}
