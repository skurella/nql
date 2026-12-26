//! NQL types: a primitive, a struct or a list, and whether it may be null;
//! comparing and composing them. Port of `types/type.py`.

use super::cardinality::{
    prefix, same_alignment, same_cardinality, Alignment, Axis, Cardinality, Minted,
};
use super::element::{FieldDef, Kind, ListType, PrimitiveType, StructType};

/// A type: a primitive, a struct or a list (`kind`), and whether a value of it
/// may be null. List types nest as struct types do. Compare alignments, axes,
/// cardinalities and types with `same_alignment`, `same_axis`,
/// `same_cardinality`, `same_kind` and `same_type`, so that what makes two
/// alignments the same is decided in one place.
#[derive(Clone, Debug, PartialEq)]
pub struct NqlType {
    pub kind: Kind,
    pub optional: bool,
}

impl NqlType {
    pub fn new(kind: impl Into<Kind>, optional: bool) -> NqlType {
        NqlType {
            kind: kind.into(),
            optional,
        }
    }

    /// A primitive.
    pub fn primitive(primitive: &PrimitiveType, optional: bool) -> NqlType {
        NqlType::new(primitive.clone(), optional)
    }

    /// A struct of `fields`.
    pub fn structure(fields: Vec<FieldDef>, optional: bool) -> NqlType {
        NqlType::new(StructType::new(fields), optional)
    }

    /// A list of `item`.
    pub fn list(alignment: Alignment, item: NqlType, optional: bool) -> NqlType {
        NqlType {
            kind: Kind::List(ListType::new(alignment, item)),
            optional,
        }
    }
}

/// The struct under all of `t`'s outer list levels, which must be one.
pub fn struct_element(t: &NqlType) -> &StructType {
    match element_kind(t) {
        Kind::Struct(s) => s,
        other => panic!("the element of a type is {other:?}, not a struct"),
    }
}

// --- The axis view ----------------------------------------------------------

/// The axes of `ty`'s outer list levels, outermost first.
pub fn cardinality_of(ty: &NqlType) -> Cardinality {
    let mut axes = Vec::new();
    let mut here = ty;
    while let Kind::List(list) = &here.kind {
        axes.push(Axis::new(list.alignment.clone(), here.optional));
        here = &list.item;
    }
    axes
}

/// The number of `ty`'s outer list levels: `cardinality_of(ty).len()`.
pub fn list_depth(ty: &NqlType) -> usize {
    let mut depth = 0;
    let mut here = ty;
    while let Kind::List(list) = &here.kind {
        depth += 1;
        here = &list.item;
    }
    depth
}

/// `ty` under all its outer list levels: not a list.
pub fn element_of(ty: &NqlType) -> &NqlType {
    let mut here = ty;
    while let Kind::List(list) = &here.kind {
        here = &list.item;
    }
    here
}

/// The primitive or struct under all of `ty`'s outer list levels.
pub fn element_kind(ty: &NqlType) -> &Kind {
    &element_of(ty).kind
}

/// `ty` under its first `depth` list levels; it has at least `depth`.
pub fn strip(ty: &NqlType, depth: usize) -> &NqlType {
    let mut here = ty;
    for _ in 0..depth {
        match &here.kind {
            Kind::List(list) => here = &list.item,
            _ => panic!("depth {depth} is past {ty:?}"),
        }
    }
    here
}

/// `ty` inside one list level per axis of `cardinality`, outermost first:
/// `strip`'s inverse.
pub fn wrap(ty: NqlType, cardinality: &[Axis]) -> NqlType {
    cardinality.iter().rev().fold(ty, |item, axis| {
        NqlType::list(axis.alignment.clone(), item, axis.optional)
    })
}

// --- Comparing and composing types ----------------------------------------

pub fn same_kind(a: &Kind, b: &Kind) -> bool {
    same_kind_with(a, b, true, true)
}

/// Lists with the same alignment and item type, structs with the same field
/// names in order and field types, or the same primitive. Types are compared
/// as `same_type_with` compares them.
pub fn same_kind_with(a: &Kind, b: &Kind, alignments: bool, optional: bool) -> bool {
    match (a, b) {
        (Kind::List(x), Kind::List(y)) => {
            if alignments && !same_alignment(&x.alignment, &y.alignment) {
                return false;
            }
            same_type_with(&x.item, &y.item, alignments, optional)
        }
        (Kind::Struct(x), Kind::Struct(y)) => {
            x.fields.len() == y.fields.len()
                && x.fields.iter().zip(&y.fields).all(|(f, g)| {
                    f.name == g.name && same_type_with(&f.ty, &g.ty, alignments, optional)
                })
        }
        (Kind::Primitive(x), Kind::Primitive(y)) => x == y,
        _ => false,
    }
}

pub fn same_type(a: &NqlType, b: &NqlType) -> bool {
    same_type_with(a, b, true, true)
}

/// Whether `a` and `b` are the same type. Without `alignments`, their
/// alignments, at every level, may differ; without `optional`, so may whether
/// each level is optional.
pub fn same_type_with(a: &NqlType, b: &NqlType, alignments: bool, optional: bool) -> bool {
    if optional && a.optional != b.optional {
        return false;
    }
    same_kind_with(&a.kind, &b.kind, alignments, optional)
}

/// The type all of `types` have, or None if there is none: they must be the
/// same type apart from alignments and `?`. It is optional at each level where
/// one of them is, with a fresh alignment minted as `origin` for every list,
/// those of struct fields included. `types` is not empty.
pub fn common_type(types: &[NqlType], origin: Minted) -> Option<NqlType> {
    let first = &types[0];
    for other in &types[1..] {
        if !same_type_with(first, other, false, false) {
            return None;
        }
    }
    let types: Vec<&NqlType> = types.iter().collect();
    Some(common_of_alike(&types, origin))
}

/// `common_type` of types that are alike apart from alignments and `?`.
fn common_of_alike(types: &[&NqlType], origin: Minted) -> NqlType {
    let kind = match &types[0].kind {
        Kind::List(_) => {
            // A fresh alignment, then the items' common type.
            let alignment = Alignment::minted(origin);
            let items: Vec<&NqlType> = types
                .iter()
                .map(|t| match &t.kind {
                    Kind::List(list) => &*list.item,
                    other => panic!("alike types, {other:?} among lists"),
                })
                .collect();
            Kind::List(ListType::new(alignment, common_of_alike(&items, origin)))
        }
        Kind::Struct(first) => {
            // Each field's common type.
            let fields = first
                .fields
                .iter()
                .enumerate()
                .map(|(index, field)| {
                    let field_types: Vec<&NqlType> = types
                        .iter()
                        .map(|t| match &t.kind {
                            Kind::Struct(s) => &s.fields[index].ty,
                            other => panic!("alike types, {other:?} among structs"),
                        })
                        .collect();
                    FieldDef {
                        name: field.name.clone(),
                        ty: common_of_alike(&field_types, origin),
                    }
                })
                .collect();
            // A record's name and links stay where every side has the same.
            let mut common = StructType::new(fields);
            let same_record = types.iter().all(|t| match &t.kind {
                Kind::Struct(s) => first.shares_links(s),
                other => panic!("alike types, {other:?} among structs"),
            });
            if same_record {
                common.name = first.name.clone();
                common.links = first.links.clone();
            }
            Kind::Struct(common)
        }
        primitive => primitive.clone(),
    };
    NqlType {
        kind,
        optional: types.iter().any(|t| t.optional),
    }
}

/// The effective type of a field of type `field_type` read from `struct_type`,
/// a struct under list levels: the field's type under those levels. No shared
/// leading part is absorbed, so an alignment may repeat (`(C, C)`). Reading a
/// field of a null struct gives null, so where the struct is optional, so is
/// the field. Paired with `relative_field_type`, its inverse when the struct
/// is not optional.
pub fn effective_field_type(field_type: &NqlType, struct_type: &NqlType) -> NqlType {
    let read = NqlType {
        kind: field_type.kind.clone(),
        optional: field_type.optional || element_of(struct_type).optional,
    };
    wrap(read, &cardinality_of(struct_type))
}

/// The type of a field whose value, computed per row of a struct at
/// `struct_cardinality`, has effective type `value_type`: `value_type` under
/// the list levels of `struct_cardinality`. Paired with
/// `effective_field_type`, its inverse.
pub fn relative_field_type(value_type: &NqlType, struct_cardinality: &[Axis]) -> NqlType {
    let depth = struct_cardinality.len();
    assert!(
        same_cardinality(
            prefix(&cardinality_of(value_type), depth),
            struct_cardinality
        ),
        "the cardinality of {value_type:?} does not start with {struct_cardinality:?}"
    );
    strip(value_type, depth).clone()
}

// --- Optional values ---------------------------------------------------------

/// Whether the value `depth` levels in, one per row of a context of length
/// `depth`, may be null: the list along axis `depth`, or past the last axis
/// the element.
pub fn is_optional_at(ty: &NqlType, depth: usize) -> bool {
    strip(ty, depth).optional
}

/// The outermost level at or inside `depth` whose value may be null, going
/// inward from `depth`: the first depth from `depth` on at which
/// `is_optional_at` holds, or `None` when nothing there or deeper is. Struct
/// fields are not entered.
pub fn outermost_optional_depth(ty: &NqlType, depth: usize) -> Option<usize> {
    (depth..=list_depth(ty)).find(|&level| is_optional_at(ty, level))
}

/// `ty` with the value `depth` levels in optional or not.
fn with_optional_at(ty: &NqlType, depth: usize, optional: bool) -> NqlType {
    let here = strip(ty, depth);
    let changed = NqlType {
        kind: here.kind.clone(),
        optional,
    };
    wrap(changed, prefix(&cardinality_of(ty), depth))
}

/// `ty` with the value `depth` levels in present: the list along axis
/// `depth`, or past the last axis the element, is not optional.
pub fn present_at(ty: &NqlType, depth: usize) -> NqlType {
    with_optional_at(ty, depth, false)
}

/// `ty` with the value `depth` levels in optional.
pub fn optional_at(ty: &NqlType, depth: usize) -> NqlType {
    with_optional_at(ty, depth, true)
}
