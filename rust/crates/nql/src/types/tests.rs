//! Tests of the type functions on hand-built types.

use super::alignments::{alignments_of, first_lists, with_fresh_first_lists};
use super::cardinality::{Alignment, Axis, Minted, Origin};
use super::element::{FieldDef, Kind, PrimitiveType};
use super::syntax::type_syntax;
use super::ty::{
    cardinality_of, common_type, effective_field_type, element_of, is_optional_at, list_depth,
    outermost_optional_depth, present_at, relative_field_type, same_type, same_type_with,
    struct_element, strip, wrap, NqlType,
};

fn prim(name: &str, optional: bool) -> NqlType {
    NqlType::new(PrimitiveType::new(name), optional)
}

/// A primitive inside one list level per `(alignment, optional)`, the element
/// optional as `optional` says.
fn list(name: &str, axes: &[(&Alignment, bool)], optional: bool) -> NqlType {
    let cardinality: Vec<Axis> = axes
        .iter()
        .map(|(a, o)| Axis::new((*a).clone(), *o))
        .collect();
    wrap(prim(name, optional), &cardinality)
}

fn strukt(fields: &[(&str, NqlType)], cardinality: Vec<Axis>) -> NqlType {
    let fields = fields
        .iter()
        .map(|(n, t)| FieldDef::new(n, t.clone()))
        .collect();
    wrap(NqlType::structure(fields, false), &cardinality)
}

#[test]
fn alignment_identity_is_by_id() {
    let a = Alignment::catalog("students");
    let b = Alignment::catalog("students");
    assert_eq!(a, a.clone());
    assert_ne!(a, b);
    assert_eq!(
        Alignment::minted(Minted::Rows).origin,
        Origin::Minted(Minted::Rows)
    );
}

#[test]
fn the_axis_view_reads_and_builds_list_levels() {
    let a = Alignment::catalog("a");
    let b = Alignment::catalog("b");
    let ty = list("int", &[(&a, false), (&b, true)], true);
    assert_eq!(list_depth(&ty), 2);
    assert_eq!(cardinality_of(&ty)[1].alignment, b);
    assert!(cardinality_of(&ty)[1].optional);
    assert_eq!(element_of(&ty), &prim("int", true));
    assert_eq!(wrap(strip(&ty, 1).clone(), &cardinality_of(&ty)[..1]), ty);
}

#[test]
fn same_type_compares_alignments_and_optional() {
    let a = Alignment::catalog("a");
    let b = Alignment::catalog("b");
    let int_a = list("int", &[(&a, false)], false);
    let int_b = list("int", &[(&b, false)], false);
    assert!(same_type(&int_a, &int_a.clone()));
    assert!(!same_type(&int_a, &int_b));
    assert!(same_type_with(&int_a, &int_b, false, true));
    let optional_list = list("int", &[(&a, true)], false);
    let optional_element = list("int", &[(&a, false)], true);
    assert!(!same_type(&int_a, &optional_list));
    assert!(!same_type(&int_a, &optional_element));
    assert!(same_type_with(&int_a, &optional_list, true, false));
    assert!(same_type_with(&int_a, &optional_element, true, false));
    assert!(!same_type_with(&int_a, &prim("int", false), false, false));
    assert!(!same_type_with(
        &prim("int", false),
        &prim("float", false),
        false,
        false
    ));
}

#[test]
fn same_type_compares_struct_fields_by_name_in_order() {
    let a = Alignment::catalog("a");
    let b = Alignment::catalog("b");
    let x = strukt(&[("x", list("int", &[(&a, false)], false))], vec![]);
    let y = strukt(&[("y", list("int", &[(&a, false)], false))], vec![]);
    let x_other = strukt(&[("x", list("int", &[(&b, false)], false))], vec![]);
    assert!(same_type(&x, &x.clone()));
    assert!(!same_type(&x, &y));
    assert!(!same_type(&x, &x_other));
    assert!(same_type_with(&x, &x_other, false, true));
}

#[test]
fn common_type_mints_fresh_alignments_and_unions_optionality() {
    let a = Alignment::catalog("a");
    let b = Alignment::catalog("b");
    let first = list("int", &[(&a, false)], false);
    let second = list("int", &[(&b, true)], true);
    let common = common_type(&[first.clone(), second.clone()], Minted::Literal).unwrap();
    assert!(element_of(&common).optional);
    let axes = cardinality_of(&common);
    assert_eq!(axes.len(), 1);
    assert!(axes[0].optional);
    assert_eq!(axes[0].alignment.minted_as(), Some(Minted::Literal));
    assert_ne!(axes[0].alignment, a);
    assert_ne!(axes[0].alignment, b);
    assert!(same_type_with(&common, &first, false, false));

    assert!(common_type(&[prim("int", false), prim("float", false)], Minted::Literal).is_none());
    assert!(common_type(&[prim("int", false), first], Minted::Literal).is_none());
}

#[test]
fn common_type_of_structs_recurses_into_fields() {
    let a = Alignment::catalog("a");
    let b = Alignment::catalog("b");
    let x = strukt(&[("n", list("int", &[(&a, false)], false))], vec![]);
    let y = strukt(&[("n", list("int", &[(&b, false)], true))], vec![]);
    let common = common_type(&[x, y], Minted::Literal).unwrap();
    let field = &struct_element(&common).fields[0];
    assert_eq!(field.name, "n");
    assert!(element_of(&field.ty).optional);
    assert_eq!(
        cardinality_of(&field.ty)[0].alignment.minted_as(),
        Some(Minted::Literal)
    );
}

#[test]
fn effective_and_relative_field_types_are_inverse() {
    let rows = Alignment::catalog("rows");
    let inner = Alignment::catalog("rows.inner");
    let struct_type = strukt(&[], vec![Axis::new(rows.clone(), false)]);
    let field_type = list("int", &[(&inner, false)], false);
    let effective = effective_field_type(&field_type, &struct_type);
    let axes = cardinality_of(&effective);
    assert_eq!(axes.len(), 2);
    assert_eq!(axes[0].alignment, rows);
    assert_eq!(axes[1].alignment, inner);
    let relative = relative_field_type(&effective, &cardinality_of(&struct_type));
    assert!(same_type(&relative, &field_type));
}

#[test]
fn a_field_of_an_optional_struct_is_optional() {
    let c = Alignment::catalog("c");
    let mut struct_type = strukt(&[], vec![]);
    struct_type.optional = true;
    // A scalar field becomes optional.
    let scalar = effective_field_type(&prim("int", false), &struct_type);
    assert!(scalar.optional);
    // A list field becomes an optional list, its elements as they were.
    let listed = effective_field_type(&list("int", &[(&c, false)], false), &struct_type);
    assert!(listed.optional);
    assert!(!element_of(&listed).optional);
}

#[test]
#[should_panic(expected = "does not start with")]
fn relative_field_type_rejects_a_foreign_prefix() {
    let a = Alignment::catalog("a");
    let b = Alignment::catalog("b");
    relative_field_type(&list("int", &[(&a, false)], false), &[Axis::new(b, false)]);
}

#[test]
fn optional_functions() {
    let a = Alignment::catalog("a");
    let b = Alignment::catalog("b");
    // The second list may be null, the element may not.
    let ty = list("int", &[(&a, false), (&b, true)], false);
    assert!(!is_optional_at(&ty, 0));
    assert!(is_optional_at(&ty, 1));
    assert!(!is_optional_at(&ty, 2));
    assert_eq!(outermost_optional_depth(&ty, 0), Some(1));
    assert_eq!(outermost_optional_depth(&ty, 2), None);
    assert!(!cardinality_of(&present_at(&ty, 1))[1].optional);
    assert!(same_type(&present_at(&ty, 0), &ty));
    let optional_element = list("int", &[(&a, false)], true);
    assert!(is_optional_at(&optional_element, 1));
    assert!(!element_of(&present_at(&optional_element, 1)).optional);
}

#[test]
#[should_panic(expected = "is past")]
fn is_optional_at_past_the_cardinality_panics() {
    is_optional_at(&prim("int", false), 1);
}

#[test]
fn alignments_of_lists_axes_then_fields() {
    let a = Alignment::catalog("a");
    let b = Alignment::catalog("b");
    let c = Alignment::catalog("c");
    let ty = strukt(
        &[
            ("x", list("int", &[(&b, false)], false)),
            ("y", list("int", &[(&c, false)], false)),
        ],
        vec![Axis::new(a.clone(), false)],
    );
    assert_eq!(alignments_of(&ty), vec![a, b, c]);
}

#[test]
fn first_lists_stop_at_the_first_list_on_each_path() {
    let a = Alignment::catalog("a");
    let b = Alignment::catalog("b");
    let c = Alignment::catalog("c");
    let inner = list("int", &[(&b, false)], false);
    let ty = strukt(
        &[
            ("x", inner.clone()),
            ("n", prim("int", false)),
            (
                "y",
                strukt(&[("z", list("int", &[(&c, false)], false))], vec![]),
            ),
        ],
        vec![],
    );
    let found = first_lists(&ty);
    assert_eq!(found.len(), 2);
    assert_eq!(found[0], inner);
    assert_eq!(cardinality_of(&found[1])[0].alignment, c);
    // The lists inside a first list are not first lists.
    let nested = strukt(&[("x", inner)], vec![Axis::new(a, false)]);
    assert_eq!(first_lists(&nested).len(), 1);
    assert_eq!(first_lists(&prim("int", false)).len(), 0);
}

#[test]
fn with_fresh_first_lists_shares_one_fresh_alignment_per_old_one() {
    let a = Alignment::catalog("a");
    let b = Alignment::catalog("b");
    let inner = Alignment::catalog("inner");
    let ty = strukt(
        &[
            ("x", list("int", &[(&a, false), (&inner, true)], false)),
            ("y", list("int", &[(&a, true)], false)),
            ("z", list("int", &[(&b, false)], false)),
        ],
        vec![],
    );
    let fresh = with_fresh_first_lists(&ty, Minted::Picked);
    let fields = &struct_element(&fresh).fields;
    let x = cardinality_of(&fields[0].ty);
    let y = cardinality_of(&fields[1].ty);
    let z = cardinality_of(&fields[2].ty);
    assert_eq!(x[0].alignment.minted_as(), Some(Minted::Picked));
    assert_eq!(x[0].alignment, y[0].alignment);
    assert_ne!(x[0].alignment, z[0].alignment);
    assert_ne!(x[0].alignment, a);
    assert!(y[0].optional);
    // What is inside a first list keeps its alignments.
    assert_eq!(x[1].alignment, inner);
    assert!(x[1].optional);
    assert!(same_type_with(&fresh, &ty, false, true));
}

#[test]
fn type_syntax_writes_nested_types() {
    let a = Alignment::catalog("a");
    let ty = strukt(
        &[
            ("f", prim("int", false)),
            ("g", list("text", &[(&a, true)], true)),
        ],
        vec![],
    );
    assert_eq!(type_syntax(&ty), "struct{f: int, g: list(text?)?}");
}

#[test]
fn primitive_names_are_the_identity() {
    assert_eq!(PrimitiveType::new("int"), PrimitiveType::new("int"));
    assert!(PrimitiveType::bool().is_bool());
    assert!(PrimitiveType::type_().is_type());
    assert!(Kind::bool().as_primitive().is_some());
}
