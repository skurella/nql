//! Tests of the type functions on hand-built types.

use super::alignments::{alignments_of, first_lists, with_fresh_first_lists};
use super::cardinality::{Alignment, Axis, Minted, Origin};
use super::element::{Element, FieldDef, PrimitiveType, StructType};
use super::ty::{
    common_type, effective_field_type, is_optional_at, is_optional_from, present_at,
    relative_field_type, same_type, same_type_with, NqlType,
};

fn prim(name: &str, optional: bool) -> NqlType {
    NqlType::new(Element::primitive(name), vec![], optional)
}

fn list(name: &str, axes: &[(&Alignment, bool)], optional: bool) -> NqlType {
    NqlType::new(
        Element::primitive(name),
        axes.iter()
            .map(|(a, o)| Axis::new((*a).clone(), *o))
            .collect(),
        optional,
    )
}

fn strukt(fields: &[(&str, NqlType)], cardinality: Vec<Axis>) -> NqlType {
    NqlType::new(
        Element::Struct(StructType::new(
            fields
                .iter()
                .map(|(n, t)| FieldDef::new(n, t.clone()))
                .collect(),
        )),
        cardinality,
        false,
    )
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
    assert!(common.optional);
    assert_eq!(common.cardinality.len(), 1);
    assert!(common.cardinality[0].optional);
    assert_eq!(
        common.cardinality[0].alignment.minted_as(),
        Some(Minted::Literal)
    );
    assert_ne!(common.cardinality[0].alignment, a);
    assert_ne!(common.cardinality[0].alignment, b);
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
    let field = &common.struct_element().fields[0];
    assert_eq!(field.name, "n");
    assert!(field.ty.optional);
    assert_eq!(
        field.ty.cardinality[0].alignment.minted_as(),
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
    assert_eq!(effective.cardinality.len(), 2);
    assert_eq!(effective.cardinality[0].alignment, rows);
    assert_eq!(effective.cardinality[1].alignment, inner);
    let relative = relative_field_type(&effective, &struct_type.cardinality);
    assert!(same_type(&relative, &field_type));
}

#[test]
fn effective_field_type_does_not_absorb_a_shared_alignment() {
    let c = Alignment::catalog("c");
    let struct_type = strukt(&[], vec![Axis::new(c.clone(), false)]);
    let field_type = list("int", &[(&c, false)], false);
    let effective = effective_field_type(&field_type, &struct_type);
    assert_eq!(effective.cardinality.len(), 2);
    assert_eq!(
        effective.cardinality[0].alignment,
        effective.cardinality[1].alignment
    );
}

#[test]
fn effective_field_type_of_an_optional_struct_makes_the_first_level_optional() {
    let c = Alignment::catalog("c");
    let mut struct_type = strukt(&[], vec![]);
    struct_type.optional = true;
    // A scalar field becomes an optional element.
    let scalar = effective_field_type(&prim("int", false), &struct_type);
    assert!(scalar.optional);
    // A list field's outermost list becomes optional.
    let listed = effective_field_type(&list("int", &[(&c, false)], false), &struct_type);
    assert!(!listed.optional);
    assert!(listed.cardinality[0].optional);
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
    // list(list(int)?) : the second axis is optional, the element is not.
    let ty = list("int", &[(&a, false), (&b, true)], false);
    assert!(!is_optional_at(&ty, 0));
    assert!(is_optional_at(&ty, 1));
    assert!(!is_optional_at(&ty, 2));
    assert!(is_optional_from(&ty, 0));
    assert!(is_optional_from(&ty, 1));
    assert!(!is_optional_from(&ty, 2));
    let present = present_at(&ty, 1);
    assert!(!present.cardinality[1].optional);
    assert!(same_type(&present_at(&ty, 0), &ty));
    let optional_element = list("int", &[(&a, false)], true);
    assert!(is_optional_at(&optional_element, 1));
    assert!(!present_at(&optional_element, 1).optional);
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
    assert_eq!(found[1].cardinality[0].alignment, c);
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
    let fields = &fresh.struct_element().fields;
    let x = &fields[0].ty.cardinality;
    let y = &fields[1].ty.cardinality;
    let z = &fields[2].ty.cardinality;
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
fn primitive_names_are_the_identity() {
    assert_eq!(PrimitiveType::new("int"), PrimitiveType::new("int"));
    assert!(PrimitiveType::bool().is_bool());
    assert!(!PrimitiveType::new("int").is_bool());
}
