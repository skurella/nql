//! The type text's alignment names and optionals. The plan text is checked
//! against Python's by `nql conformance`.

use super::*;
use crate::plan::format::TypeFormatter;

#[test]
fn types_name_alignments_in_first_seen_order() {
    let (a, b) = (Alignment::catalog("a"), Alignment::catalog("b"));
    let mut formatter = TypeFormatter::new();
    let ty = at(&[&a], strukt(&[("x", list("int", &[&b]))]));
    assert_eq!(formatter.format(&ty), "{x: int @ (B,)} @ (A,)");
    assert_eq!(formatter.format(&list("int", &[&b, &a])), "int @ (B, A)");
}

#[test]
fn types_mark_optional_elements_and_lists() {
    let (a, b) = (Alignment::catalog("a"), Alignment::catalog("b"));
    let ty = maybe_list(&a, NqlType::list(b.clone(), optional("int"), false));
    assert_eq!(TypeFormatter::new().format(&ty), "int? @ (A?, B)");
}

#[test]
fn alignment_names_go_past_z() {
    let alignments: Vec<Alignment> = (0..28).map(|_| Alignment::catalog("a")).collect();
    let refs: Vec<&Alignment> = alignments.iter().collect();
    let names = TypeFormatter::new()
        .alignment_names(&crate::types::ty::cardinality_of(&list("int", &refs)));
    assert_eq!(names[25..], ["Z", "AA", "AB"]);
}
