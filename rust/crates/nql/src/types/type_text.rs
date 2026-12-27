//! A type as text, as a query's type and plan are shown.

use std::collections::HashMap;

use crate::types::alignment::Alignment;
use crate::types::cardinality::Axis;
use crate::types::nql_type::{ElementKind, NqlType};

/// Writes types, naming alignments A, B, …, Z, AA in the order it first sees
/// them. An alignment keeps its name for the life of the formatter.
#[derive(Debug, Default)]
pub struct TypeFormatter {
    /// The name of each alignment seen. Holding the alignments keeps their
    /// addresses from being reused.
    names: HashMap<Alignment, String>,
}

impl TypeFormatter {
    /// `nql_type` as `element @ (A, B)`. An optional element is `element?`,
    /// and a list that may be null marks its axis's alignment: `int @ (A?,)`
    /// is an optional list, `int @ (A, B?)` a list of optional lists.
    pub fn format(&mut self, nql_type: &NqlType) -> String {
        // The type's own axes are named before its fields'.
        let cardinality = nql_type.cardinality();
        let names = self.alignment_names(&cardinality);

        // The element, a primitive's name or the fields of a struct.
        let mut text = match nql_type.element_kind() {
            ElementKind::Primitive(primitive) => primitive.name().to_string(),
            ElementKind::Struct(struct_type) => {
                let fields: Vec<String> = struct_type
                    .fields
                    .iter()
                    .map(|f| format!("{}: {}", f.name, self.format(&f.field_type)))
                    .collect();
                format!("{{{}}}", fields.join(", "))
            }
        };
        if nql_type.element().optional {
            text.push('?');
        }

        // The axes, `@ (A, B?)`; one axis is written `@ (A,)`.
        if cardinality.is_empty() {
            return text;
        }
        let axes: Vec<String> = names
            .into_iter()
            .zip(&cardinality)
            .map(|(name, axis)| if axis.optional { name + "?" } else { name })
            .collect();
        let comma = if axes.len() == 1 { "," } else { "" };
        format!("{text} @ ({}{comma})", axes.join(", "))
    }

    /// The names of the alignments of `cardinality`, outermost first.
    pub fn alignment_names(&mut self, cardinality: &[Axis]) -> Vec<String> {
        cardinality
            .iter()
            .map(|axis| {
                let named = self.names.len();
                let entry = self.names.entry(axis.alignment.clone());
                entry.or_insert_with(|| letters(named)).clone()
            })
            .collect()
    }
}

/// The name of the alignment named after `named` others: A to Z, then AA, AB
/// and so on.
fn letters(named: usize) -> String {
    let mut remaining = named + 1;
    let mut name = String::new();
    while remaining > 0 {
        let letter = (remaining - 1) % 26;
        name.insert(0, char::from(b'A' + letter as u8));
        remaining = (remaining - 1) / 26;
    }
    name
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::test_support::{axis, int, optional, optional_axis, primitive, struct_of};

    fn format(nql_type: &NqlType) -> String {
        TypeFormatter::default().format(nql_type)
    }

    #[test]
    fn each_optional_level_is_marked() {
        assert_eq!(format(&int()), "int");
        assert_eq!(format(&optional(int())), "int?");
        assert_eq!(format(&int().wrap(&[optional_axis()])), "int @ (A?,)");
        assert_eq!(
            format(&optional(int()).wrap(&[axis(), optional_axis()])),
            "int? @ (A, B?)"
        );
    }

    #[test]
    fn a_structs_axes_are_named_before_its_fields() {
        let marks = optional(int()).wrap(&[axis()]);
        let inner = optional(struct_of(&[("marks", marks)]));
        let fields = [("name", primitive("text")), ("transcript", inner)];
        let rows = struct_of(&fields).wrap(&[axis()]);

        assert_eq!(
            format(&rows),
            "{name: text, transcript: {marks: int? @ (B,)}?} @ (A,)"
        );
        assert_eq!(format(&struct_of(&[])), "{}");
    }

    #[test]
    fn an_alignment_keeps_its_name_for_the_life_of_the_formatter() {
        let (a, b) = (axis(), axis());
        let mut formatter = TypeFormatter::default();

        let first = formatter.format(&int().wrap(&[a.clone(), a.clone()]));
        let second = formatter.format(&int().wrap(&[b.clone(), a.clone()]));

        assert_eq!(first, "int @ (A, A)");
        assert_eq!(second, "int @ (B, A)");
        assert_eq!(formatter.alignment_names(&[a, b]), ["A", "B"]);
        assert!(formatter.alignment_names(&[]).is_empty());
    }

    #[test]
    fn names_go_on_to_two_letters_after_z() {
        let axes: Vec<Axis> = (0..53).map(|_| axis()).collect();

        let names = TypeFormatter::default().alignment_names(&axes);

        assert_eq!(names[25..28], ["Z", "AA", "AB"]);
        assert_eq!(names[51..], ["AZ", "BA"]);
    }
}
