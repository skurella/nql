//! NQL types: an element at a cardinality, and comparing and composing them.

use super::cardinality::{
    prefix, same_cardinality, same_cardinality_with, suffix, Alignment, Axis, Cardinality, Minted,
};
use super::element::{Element, FieldDef, PrimitiveType, StructType};

/// An element type at a cardinality. `optional` says whether the element may
/// be null; whether a list may be null is its axis's (`Axis::optional`).
/// Compare alignments, axes, cardinalities and types with `same_alignment`,
/// `same_axis`, `same_cardinality`, `same_element` and `same_type`, so that
/// what makes two alignments the same is decided in one place.
#[derive(Clone, Debug, PartialEq)]
pub struct NqlType {
    pub element: Element,
    pub cardinality: Cardinality,
    pub optional: bool,
}

impl NqlType {
    pub fn new(element: Element, cardinality: Cardinality, optional: bool) -> NqlType {
        NqlType {
            element,
            cardinality,
            optional,
        }
    }

    /// A primitive at no cardinality.
    pub fn primitive(primitive: &PrimitiveType, optional: bool) -> NqlType {
        NqlType::new(Element::Primitive(primitive.clone()), Vec::new(), optional)
    }

    /// The element of `self`, which must be a struct.
    pub fn struct_element(&self) -> &StructType {
        struct_element(self)
    }
}

/// The element of `t`, which must be a struct.
pub fn struct_element(t: &NqlType) -> &StructType {
    match &t.element {
        Element::Struct(s) => s,
        Element::Primitive(_) => panic!("the element of {t:?} is not a struct"),
    }
}

// --- Comparing and composing types ----------------------------------------

pub fn same_element(a: &Element, b: &Element) -> bool {
    same_element_with(a, b, true, true)
}

/// Equal scalars, or structs with the same field names in order and the same
/// field types, compared as `same_type_with` compares them.
pub fn same_element_with(a: &Element, b: &Element, alignments: bool, optional: bool) -> bool {
    match (a, b) {
        (Element::Struct(x), Element::Struct(y)) => {
            x.fields.len() == y.fields.len()
                && x.fields.iter().zip(&y.fields).all(|(f, g)| {
                    f.name == g.name && same_type_with(&f.ty, &g.ty, alignments, optional)
                })
        }
        _ => a == b,
    }
}

pub fn same_type(a: &NqlType, b: &NqlType) -> bool {
    same_type_with(a, b, true, true)
}

/// Whether `a` and `b` are the same type: as many list levels, and the same
/// element. Without `alignments`, their alignments, struct fields' included,
/// may differ; without `optional`, so may whether each list level, the
/// element and each struct field are optional.
pub fn same_type_with(a: &NqlType, b: &NqlType, alignments: bool, optional: bool) -> bool {
    if !same_element_with(&a.element, &b.element, alignments, optional) {
        return false;
    }
    if !same_cardinality_with(&a.cardinality, &b.cardinality, alignments, optional) {
        return false;
    }
    let element_optional_differs = optional && a.optional != b.optional;
    !element_optional_differs
}

/// The type all of `types` have, or None if there is none: they must be the
/// same type apart from alignments and `?`. It is optional wherever one of
/// them is (each list level, the element and each struct field's), with a
/// fresh alignment minted as `origin` for every axis, those of struct fields
/// included. `types` is not empty.
pub fn common_type(types: &[NqlType], origin: Minted) -> Option<NqlType> {
    // The types must be alike apart from alignments and `?`.
    let first = &types[0];
    for other in &types[1..] {
        if !same_type_with(first, other, false, false) {
            return None;
        }
    }

    // A fresh alignment per axis, optional where a list there may be null.
    let cardinality = (0..first.cardinality.len())
        .map(|level| {
            Axis::new(
                Alignment::minted(origin),
                types.iter().any(|t| t.cardinality[level].optional),
            )
        })
        .collect();

    // The element, and each struct field's common type.
    let element = match &first.element {
        Element::Struct(first_struct) => {
            let mut common_fields = Vec::with_capacity(first_struct.fields.len());
            for (index, field_def) in first_struct.fields.iter().enumerate() {
                let field_types: Vec<NqlType> = types
                    .iter()
                    .map(|t| struct_element(t).fields[index].ty.clone())
                    .collect();
                let field_type = common_type(&field_types, origin)
                    .expect("fields of the same shape have a common type");
                common_fields.push(FieldDef {
                    name: field_def.name.clone(),
                    ty: field_type,
                });
            }
            Element::Struct(StructType {
                fields: common_fields,
            })
        }
        primitive => primitive.clone(),
    };
    Some(NqlType {
        element,
        cardinality,
        optional: types.iter().any(|t| t.optional),
    })
}

/// The effective type of a field whose relative type is `field_type`, read
/// from a struct of type `struct_type`: the struct's cardinality followed by
/// `field_type`'s own. Plain concatenation: no shared leading part is
/// absorbed, so an alignment may repeat (`(C, C)`). Reading a field of a
/// null struct gives null, so where the struct is optional, so is the
/// field's first level: its outermost list, or the field itself. Paired with
/// `relative_field_type`, its inverse when the struct is not optional.
pub fn effective_field_type(field_type: &NqlType, struct_type: &NqlType) -> NqlType {
    let mut field_cardinality = field_type.cardinality.clone();
    let mut element_optional = field_type.optional;
    // Reading a field of a null struct gives null: the field's first level,
    // its outermost list or the field itself, becomes optional.
    if struct_type.optional {
        if let Some(first) = field_cardinality.first_mut() {
            first.optional = true;
        } else {
            element_optional = true;
        }
    }
    let mut cardinality = struct_type.cardinality.clone();
    cardinality.extend(field_cardinality);
    NqlType {
        element: field_type.element.clone(),
        cardinality,
        optional: element_optional,
    }
}

/// The relative type of a field whose value, computed per row of a struct at
/// `struct_cardinality`, has effective type `value_type`: `value_type` with
/// `struct_cardinality` stripped from the start of its cardinality. Paired
/// with `effective_field_type`, its inverse.
pub fn relative_field_type(value_type: &NqlType, struct_cardinality: &[Axis]) -> NqlType {
    let depth = struct_cardinality.len();
    assert!(
        same_cardinality(prefix(&value_type.cardinality, depth), struct_cardinality),
        "the cardinality of {value_type:?} does not start with {struct_cardinality:?}"
    );
    NqlType {
        element: value_type.element.clone(),
        cardinality: suffix(&value_type.cardinality, depth).to_vec(),
        optional: value_type.optional,
    }
}

// --- Optional values ---------------------------------------------------------

/// Whether the value `depth` levels in, one per row of a context of length
/// `depth`, may be null: the list along axis `depth`, or past the last axis
/// the element.
pub fn is_optional_at(ty: &NqlType, depth: usize) -> bool {
    assert!(
        depth <= ty.cardinality.len(),
        "depth {depth} is past {ty:?}"
    );
    if depth == ty.cardinality.len() {
        return ty.optional;
    }
    ty.cardinality[depth].optional
}

/// Whether anything `depth` levels in or deeper may be null: a list along
/// axis `depth` or a later one, or the element.
pub fn is_optional_from(ty: &NqlType, depth: usize) -> bool {
    ty.optional
        || suffix(&ty.cardinality, depth)
            .iter()
            .any(|axis| axis.optional)
}

/// `ty` with the value `depth` levels in present: the list along axis
/// `depth`, or past the last axis the element, is not optional.
pub fn present_at(ty: &NqlType, depth: usize) -> NqlType {
    assert!(
        depth <= ty.cardinality.len(),
        "depth {depth} is past {ty:?}"
    );
    if depth == ty.cardinality.len() {
        return NqlType {
            element: ty.element.clone(),
            cardinality: ty.cardinality.clone(),
            optional: false,
        };
    }
    let mut cardinality = ty.cardinality.clone();
    cardinality[depth].optional = false;
    NqlType {
        element: ty.element.clone(),
        cardinality,
        optional: ty.optional,
    }
}
