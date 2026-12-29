//! What a type is: a primitive, a struct or a list, and whether it may be
//! null; comparing and composing types.

use std::collections::HashMap;
use std::sync::Arc;

use crate::types::alignment::{Alignment, Minted, Origin};
use crate::types::cardinality::{Axis, Cardinality};

/// A primitive type: one the language declares, or one a type catalog does.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum PrimitiveType {
    /// The type of a filter's predicate.
    Bool,
    /// The type of a type as a value, such as the value of the name `int`.
    Type,
    /// A primitive a type catalog declares.
    Catalog(CatalogPrimitive),
}

impl PrimitiveType {
    /// The primitive named `name`: the language's, or else a catalog's.
    /// Panics on `struct` and `list`, which name no primitive.
    pub fn from_name(name: &str) -> PrimitiveType {
        match name {
            "bool" => PrimitiveType::Bool,
            "type" => PrimitiveType::Type,
            _ => PrimitiveType::Catalog(CatalogPrimitive::new(name)),
        }
    }

    /// The name a query writes the type by.
    pub fn name(&self) -> &str {
        match self {
            PrimitiveType::Bool => "bool",
            PrimitiveType::Type => "type",
            PrimitiveType::Catalog(primitive) => primitive.name(),
        }
    }
}

/// A primitive a type catalog declares. Its name is never one of the
/// language's own, so each primitive has one form.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct CatalogPrimitive {
    name: Arc<str>,
}

impl CatalogPrimitive {
    /// The primitive named `name`. Panics if the language reserves the name.
    pub fn new(name: &str) -> CatalogPrimitive {
        let reserved = ["bool", "type", "struct", "list"].contains(&name);
        assert!(!reserved, "'{name}' is a reserved name");
        CatalogPrimitive { name: name.into() }
    }

    /// The name the type catalog declares.
    pub fn name(&self) -> &str {
        &self.name
    }
}

/// A field of a struct type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldDef {
    pub name: String,
    /// The field's type, without the struct's list levels.
    pub field_type: NqlType,
}

/// A struct: its fields, in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StructType {
    /// The fields, in the order a struct value holds their values.
    pub fields: Arc<[FieldDef]>,
}

impl StructType {
    /// The position of the field `name`, if there is one.
    pub fn field_index(&self, name: &str) -> Option<usize> {
        self.fields.iter().position(|field| field.name == name)
    }

    /// The field `name`, if there is one.
    pub fn field(&self, name: &str) -> Option<&FieldDef> {
        self.fields.iter().find(|field| field.name == name)
    }
}

/// A list: the alignment of its lists, and the type of their immediate
/// elements.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListType {
    pub alignment: Alignment,
    pub item: Arc<NqlType>,
}

/// What a type is, apart from whether it may be null.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    Primitive(PrimitiveType),
    Struct(StructType),
    List(ListType),
}

/// What is under all of a type's outer list levels: its element's kind, which
/// is never a list. `==` includes the alignments of lists in struct fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ElementKind<'a> {
    Primitive(&'a PrimitiveType),
    Struct(&'a StructType),
}

impl ElementKind<'_> {
    /// The kind of a type that is this element.
    pub fn to_kind(self) -> Kind {
        match self {
            ElementKind::Primitive(primitive) => Kind::Primitive(primitive.clone()),
            ElementKind::Struct(struct_type) => Kind::Struct(struct_type.clone()),
        }
    }
}

/// A type: a primitive, a struct or a list, and whether a value of it may be
/// null. List types nest as struct types do: `list(int?)` is a list whose
/// item is optional, and `list(int)?` an optional list. `==` compares
/// alignments and whether each level is optional, at every depth. A clone
/// shares what is nested, its fields' types and its item type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NqlType {
    /// What the type is.
    pub kind: Kind,
    /// Whether a value of the type may be null.
    pub optional: bool,
}

impl NqlType {
    /// The axes of the outer list levels, outermost first.
    pub fn cardinality(&self) -> Cardinality {
        let mut axes = Vec::new();
        let mut here = self;
        while let Kind::List(list) = &here.kind {
            axes.push(Axis {
                alignment: list.alignment.clone(),
                optional: here.optional,
            });
            here = &list.item;
        }
        axes
    }

    /// How many outer list levels the type has.
    pub fn depth(&self) -> usize {
        match &self.kind {
            Kind::List(list) => 1 + list.item.depth(),
            Kind::Primitive(_) | Kind::Struct(_) => 0,
        }
    }

    /// The type under all the outer list levels: not a list.
    pub fn element(&self) -> &NqlType {
        match &self.kind {
            Kind::List(list) => list.item.element(),
            Kind::Primitive(_) | Kind::Struct(_) => self,
        }
    }

    /// The primitive or struct under all the outer list levels.
    pub fn element_kind(&self) -> ElementKind<'_> {
        match &self.kind {
            Kind::Primitive(primitive) => ElementKind::Primitive(primitive),
            Kind::Struct(struct_type) => ElementKind::Struct(struct_type),
            Kind::List(list) => list.item.element_kind(),
        }
    }

    /// The struct under all the outer list levels. Panics if the element is a
    /// primitive.
    pub fn struct_element(&self) -> &StructType {
        match self.element_kind() {
            ElementKind::Struct(struct_type) => struct_type,
            ElementKind::Primitive(primitive) => {
                panic!("the element is '{}', not a struct", primitive.name())
            }
        }
    }

    /// The type under the first `depth` list levels. Panics if there are
    /// fewer.
    pub fn strip(&self, depth: usize) -> &NqlType {
        let mut here = self;
        for _ in 0..depth {
            let Kind::List(list) = &here.kind else {
                panic!("depth {depth} is past the list levels of {self:?}");
            };
            here = &list.item;
        }
        here
    }

    /// The type inside one list level per axis of `cardinality`, outermost
    /// first: the inverse of [`NqlType::strip`].
    pub fn wrap(self, cardinality: &[Axis]) -> NqlType {
        cardinality.iter().rev().fold(self, |item, axis| NqlType {
            kind: Kind::List(ListType {
                alignment: axis.alignment.clone(),
                item: Arc::new(item),
            }),
            optional: axis.optional,
        })
    }

    /// Whether `self` and `other` are the same type, except that their
    /// alignments, at every level, may differ.
    pub fn same_apart_from_alignments(&self, other: &NqlType) -> bool {
        self.same_shape(other, true)
    }

    /// Whether `self` and `other` are alike apart from alignments, and, unless
    /// `compare_optional`, apart from which levels are optional.
    fn same_shape(&self, other: &NqlType, compare_optional: bool) -> bool {
        // A type is like itself: what two types share is not walked.
        if std::ptr::eq(self, other) {
            return true;
        }

        let optional_differs = compare_optional && self.optional != other.optional;
        if optional_differs {
            return false;
        }
        match (&self.kind, &other.kind) {
            (Kind::Primitive(a), Kind::Primitive(b)) => a == b,
            (Kind::List(a), Kind::List(b)) => a.item.same_shape(&b.item, compare_optional),
            (Kind::Struct(a), Kind::Struct(b)) => {
                a.fields.len() == b.fields.len()
                    && a.fields.iter().zip(b.fields.iter()).all(|(x, y)| {
                        x.name == y.name && x.field_type.same_shape(&y.field_type, compare_optional)
                    })
            }
            _ => false,
        }
    }

    /// Whether the value `depth` levels in may be null: the list along axis
    /// `depth`, or past the last axis the element.
    pub fn is_optional_at(&self, depth: usize) -> bool {
        self.strip(depth).optional
    }

    /// The first depth from `depth` inward whose value may be null, or `None`
    /// when nothing there or deeper is. Struct fields are not entered.
    pub fn outermost_optional_depth(&self, depth: usize) -> Option<usize> {
        (depth..=self.depth()).find(|&level| self.is_optional_at(level))
    }

    /// The type with the value `depth` levels in present: the list along axis
    /// `depth`, or past the last axis the element, is not optional.
    pub fn present_at(&self, depth: usize) -> NqlType {
        self.with_optional_at(depth, false)
    }

    /// The type with the value `depth` levels in optional.
    pub fn optional_at(&self, depth: usize) -> NqlType {
        self.with_optional_at(depth, true)
    }

    fn with_optional_at(&self, depth: usize, optional: bool) -> NqlType {
        let kind = self.strip(depth).kind.clone();
        NqlType { kind, optional }.wrap(&self.cardinality()[..depth])
    }

    /// Every alignment in the type: its axes', then those of its struct
    /// fields' types, recursively.
    pub fn alignments(&self) -> Vec<Alignment> {
        let axes = self.cardinality().into_iter();
        let mut alignments: Vec<Alignment> = axes.map(|axis| axis.alignment).collect();
        if let ElementKind::Struct(struct_type) = self.element_kind() {
            for field in struct_type.fields.iter() {
                alignments.extend(field.field_type.alignments());
            }
        }
        alignments
    }

    /// The first list on each path into the type, in field order: the type
    /// itself when it is a list, otherwise those of its struct fields' types,
    /// through struct fields that are not lists. The lists inside a first list
    /// are not first lists.
    pub fn first_lists(&self) -> Vec<&NqlType> {
        match &self.kind {
            Kind::List(_) => vec![self],
            Kind::Struct(struct_type) => {
                let fields = struct_type.fields.iter();
                fields.flat_map(|f| f.field_type.first_lists()).collect()
            }
            Kind::Primitive(_) => Vec::new(),
        }
    }

    /// The type with a fresh alignment, minted as `minted`, for each of its
    /// [first lists](NqlType::first_lists): one per alignment those lists had,
    /// so first lists that shared an alignment share the fresh one, and others
    /// get different ones. What is inside a first list keeps its alignments.
    pub fn with_fresh_first_lists(&self, minted: Minted) -> NqlType {
        self.freshen(minted, &mut HashMap::new())
    }

    /// [`NqlType::with_fresh_first_lists`], where `fresh` holds the new
    /// alignment for each old one met so far.
    fn freshen(&self, minted: Minted, fresh: &mut HashMap<Alignment, Alignment>) -> NqlType {
        let kind = match &self.kind {
            Kind::List(list) => {
                let alignment = fresh
                    .entry(list.alignment.clone())
                    .or_insert_with(|| Alignment::new(Origin::Minted(minted)));
                Kind::List(ListType {
                    alignment: alignment.clone(),
                    item: list.item.clone(),
                })
            }
            Kind::Struct(struct_type) => {
                let fields = struct_type.fields.iter().map(|field| FieldDef {
                    name: field.name.clone(),
                    field_type: field.field_type.freshen(minted, fresh),
                });
                Kind::Struct(StructType {
                    fields: fields.collect(),
                })
            }
            Kind::Primitive(primitive) => Kind::Primitive(primitive.clone()),
        };
        NqlType {
            kind,
            optional: self.optional,
        }
    }
}

/// The type all of `types` have, or `None` if there is none: they must be the
/// same apart from alignments and which levels are optional. It is optional at
/// each level where one of them is, with a fresh alignment minted as `minted`
/// for every list, those of struct fields included. Panics if `types` is
/// empty.
pub fn common_type(types: &[&NqlType], minted: Minted) -> Option<NqlType> {
    let (first, rest) = types.split_first().expect("there is at least one type");
    let alike = rest.iter().all(|other| first.same_shape(other, false));
    alike.then(|| merge(types, minted))
}

/// [`common_type`] of types already known to be alike.
fn merge(types: &[&NqlType], minted: Minted) -> NqlType {
    let kind = match &types[0].kind {
        Kind::Primitive(primitive) => Kind::Primitive(primitive.clone()),
        // A fresh alignment, and the items' common type.
        Kind::List(_) => {
            let items: Vec<&NqlType> = types.iter().map(|t| t.strip(1)).collect();
            Kind::List(ListType {
                alignment: Alignment::new(Origin::Minted(minted)),
                item: Arc::new(merge(&items, minted)),
            })
        }
        // Each field's common type.
        Kind::Struct(struct_type) => {
            let fields = struct_type.fields.iter().enumerate().map(|(index, field)| {
                let field_types: Vec<&NqlType> = types
                    .iter()
                    .map(|t| &t.struct_element().fields[index].field_type)
                    .collect();
                FieldDef {
                    name: field.name.clone(),
                    field_type: merge(&field_types, minted),
                }
            });
            Kind::Struct(StructType {
                fields: fields.collect(),
            })
        }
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
/// the field. [`relative_field_type`] is its inverse when the struct is not
/// optional.
pub fn effective_field_type(field_type: &NqlType, struct_type: &NqlType) -> NqlType {
    let read = NqlType {
        kind: field_type.kind.clone(),
        optional: field_type.optional || struct_type.element().optional,
    };
    read.wrap(&struct_type.cardinality())
}

/// The type of a field whose value, computed per row of a struct at
/// `struct_cardinality`, has effective type `value_type`: `value_type` under
/// the list levels of `struct_cardinality`. It is the inverse of
/// [`effective_field_type`]. Panics if `value_type`'s cardinality does not
/// start with `struct_cardinality`.
pub fn relative_field_type(value_type: &NqlType, struct_cardinality: &[Axis]) -> NqlType {
    let starts_with_struct = value_type.cardinality().starts_with(struct_cardinality);
    assert!(
        starts_with_struct,
        "the cardinality of {value_type:?} does not start with {struct_cardinality:?}"
    );
    value_type.strip(struct_cardinality.len()).clone()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::cardinality::has_alignment;
    use crate::types::test_support::{axis, int, optional, optional_axis, primitive, struct_of};

    #[test]
    fn a_name_gives_the_languages_primitive_or_a_catalogs() {
        for name in ["bool", "type", "int"] {
            assert_eq!(PrimitiveType::from_name(name).name(), name);
        }
        assert_eq!(PrimitiveType::from_name("bool"), PrimitiveType::Bool);
        assert_eq!(PrimitiveType::from_name("type"), PrimitiveType::Type);
    }

    #[test]
    #[should_panic(expected = "'list' is a reserved name")]
    fn a_catalog_primitive_cannot_have_a_reserved_name() {
        CatalogPrimitive::new("list");
    }

    #[test]
    fn every_reserved_name_is_rejected() {
        for name in ["bool", "type", "struct", "list"] {
            let made = std::panic::catch_unwind(|| CatalogPrimitive::new(name));

            assert!(made.is_err(), "'{name}' was accepted");
        }
    }

    #[test]
    fn a_field_is_found_by_name() {
        let nql_type = struct_of(&[("x", int()), ("y", primitive("text"))]);
        let struct_type = nql_type.struct_element();

        assert_eq!(struct_type.field_index("y"), Some(1));
        assert_eq!(struct_type.field("y").map(|f| &f.name[..]), Some("y"));
        assert_eq!(struct_type.field_index("z"), None);
        assert_eq!(struct_type.field("z"), None);
        assert_eq!(struct_of(&[]).struct_element().field("x"), None);
    }

    #[test]
    fn a_field_of_a_struct_in_lists_is_under_the_structs_lists() {
        let a = axis();
        let structs = struct_of(&[]).wrap(std::slice::from_ref(&a));

        assert_eq!(
            effective_field_type(&int(), &structs),
            int().wrap(std::slice::from_ref(&a))
        );
    }

    #[test]
    fn a_field_in_a_struct_without_lists_keeps_its_type() {
        let field_type = optional(int()).wrap(&[axis()]);

        assert_eq!(
            effective_field_type(&field_type, &struct_of(&[])),
            field_type
        );
    }

    #[test]
    fn a_field_type_concatenates_without_absorbing_a_shared_prefix() {
        // A field may repeat its struct's alignment, as `nested` in
        // `courses.{nested: courses}` does: the axes are not merged.
        let a = axis();
        let structs = struct_of(&[]).wrap(std::slice::from_ref(&a));
        let field_type = int().wrap(std::slice::from_ref(&a));

        assert_eq!(
            effective_field_type(&field_type, &structs),
            int().wrap(&[a.clone(), a])
        );
    }

    #[test]
    fn an_optional_field_stays_optional() {
        let a = axis();
        let structs = struct_of(&[]).wrap(std::slice::from_ref(&a));

        assert_eq!(
            effective_field_type(&optional(int()), &structs),
            optional(int()).wrap(&[a])
        );
    }

    #[test]
    fn a_field_of_a_struct_in_optional_lists_is_under_optional_lists() {
        let a = optional_axis();
        let structs = struct_of(&[]).wrap(std::slice::from_ref(&a));

        assert_eq!(effective_field_type(&int(), &structs), int().wrap(&[a]));
    }

    #[test]
    fn a_field_of_an_optional_struct_is_optional() {
        // `{f: int}?` gives `f: int?`.
        assert_eq!(
            effective_field_type(&int(), &optional(struct_of(&[]))),
            optional(int())
        );
    }

    #[test]
    fn a_list_field_of_an_optional_struct_is_an_optional_list() {
        // `transcript: {marks: list(int?)}?` gives `transcript.marks: list(int?)?`.
        let a = axis();
        let marks = optional(int()).wrap(std::slice::from_ref(&a));

        let read = effective_field_type(&marks, &optional(struct_of(&[])));

        assert_eq!(read, optional(marks));
    }

    #[test]
    fn a_field_of_optional_struct_elements_is_optional_past_the_list() {
        // `rows: list({f: int}?)` gives `rows.f: list(int?)`.
        let rows = axis();
        let structs = optional(struct_of(&[])).wrap(std::slice::from_ref(&rows));

        assert_eq!(
            effective_field_type(&int(), &structs),
            optional(int()).wrap(&[rows])
        );
    }

    #[test]
    fn a_relative_field_type_drops_the_leading_axes() {
        let (outer, inner) = (axis(), optional_axis());
        let nql_type = optional(int()).wrap(&[outer.clone(), inner.clone()]);

        assert_eq!(
            relative_field_type(&nql_type, &[outer]),
            optional(int()).wrap(&[inner])
        );
        assert_eq!(relative_field_type(&nql_type, &[]), nql_type);
    }

    #[test]
    #[should_panic(expected = "does not start with")]
    fn a_relative_field_type_needs_the_structs_cardinality_first() {
        relative_field_type(&int().wrap(&[axis()]), &[axis()]);
    }

    #[test]
    fn struct_types_compare_fields_by_name_and_type() {
        let struct_type = struct_of(&[("x", int())]);
        let others = [
            struct_of(&[("y", int())]),
            struct_of(&[]),
            struct_of(&[("x", int()), ("y", int())]),
            struct_of(&[("x", primitive("text"))]),
            struct_of(&[("x", int().wrap(&[axis()]))]),
            struct_of(&[("x", optional(int()))]),
        ];

        assert_eq!(struct_type, struct_of(&[("x", int())]));
        for other in others {
            assert_ne!(struct_type, other);
            assert!(!struct_type.same_apart_from_alignments(&other));
        }
    }

    #[test]
    fn types_compare_alignments_and_whether_the_element_may_be_null() {
        let a = axis();
        let ints = int().wrap(std::slice::from_ref(&a));
        let others = int().wrap(&[axis()]);

        assert_eq!(ints, int().wrap(&[a]));
        assert_ne!(ints, others);
        assert!(ints.same_apart_from_alignments(&others));
        assert_ne!(int(), optional(int()));
        assert!(!int().same_apart_from_alignments(&optional(int())));
        assert!(!int().same_apart_from_alignments(&ints));
    }

    #[test]
    fn a_level_is_optional_where_its_list_or_the_element_is() {
        let nql_type = int().wrap(&[axis(), optional_axis()]);

        let optional_levels = [0, 1, 2].map(|depth| nql_type.is_optional_at(depth));

        assert_eq!(optional_levels, [false, true, false]);
    }

    #[test]
    fn a_level_can_be_made_optional_or_present() {
        let (first, second) = (optional_axis(), axis());
        let nql_type = int().wrap(&[first.clone(), second.clone()]);

        for depth in 0..3 {
            let made = nql_type.optional_at(depth);

            assert!(made.is_optional_at(depth));
            assert_eq!(made.present_at(depth), nql_type.present_at(depth));
        }
        let optional_second = Axis {
            alignment: second.alignment,
            optional: true,
        };
        assert_eq!(
            nql_type.optional_at(1).cardinality(),
            [first, optional_second]
        );
        // The levels outside the depth stay optional.
        assert_eq!(nql_type.present_at(1), nql_type);
        assert_eq!(nql_type.present_at(2), nql_type);
    }

    #[test]
    fn the_outermost_optional_depth_goes_inward_from_the_depth() {
        // `list(list(int?)?)`: the inner lists and the element may be null.
        let nql_type = optional(int()).wrap(&[axis(), optional_axis()]);

        let depths = [0, 1, 2, 3].map(|depth| nql_type.outermost_optional_depth(depth));

        assert_eq!(depths, [Some(1), Some(1), Some(2), None]);
        assert_eq!(int().outermost_optional_depth(0), None);
        assert_eq!(int().wrap(&[axis()]).outermost_optional_depth(0), None);
    }

    /// A struct whose one field `name` is a list of ints with a new alignment.
    fn ints_in(name: &str, list_optional: bool, element_optional: bool) -> NqlType {
        let element = NqlType {
            kind: int().kind,
            optional: element_optional,
        };
        let list = Axis {
            alignment: axis().alignment,
            optional: list_optional,
        };
        struct_of(&[(name, element.wrap(&[list]))])
    }

    /// The axes of the first field of the struct under `nql_type`'s lists.
    fn field_axes(nql_type: &NqlType) -> Cardinality {
        nql_type.struct_element().fields[0].field_type.cardinality()
    }

    #[test]
    fn a_common_type_is_optional_where_one_is_and_has_fresh_alignments() {
        let a = ints_in("xs", false, true);
        let b = ints_in("xs", true, false);

        let common = common_type(&[&a, &b], Minted::Literal).expect("the types are alike");

        assert!(common.same_apart_from_alignments(&ints_in("xs", true, true)));
        let old_axes = [field_axes(&a), field_axes(&b)].concat();
        for alignment in common.alignments() {
            assert_eq!(alignment.origin(), &Origin::Minted(Minted::Literal));
            assert!(!has_alignment(&old_axes, &alignment));
        }
    }

    #[test]
    fn a_common_type_of_one_type_has_fresh_alignments() {
        let a = ints_in("xs", false, false).wrap(&[axis()]);

        let common = common_type(&[&a], Minted::Literal).expect("there is one type");

        assert!(common.same_apart_from_alignments(&a));
        assert_ne!(common, a);
        assert_eq!(common.alignments().len(), 2);
    }

    #[test]
    fn there_is_no_common_type_of_different_shapes() {
        let a = ints_in("xs", false, false);
        let others = [
            ints_in("ys", false, false),
            struct_of(&[]),
            int(),
            a.clone().wrap(&[axis()]),
        ];

        for other in others {
            assert_eq!(common_type(&[&a, &other], Minted::Literal), None);
        }
        let text = primitive("text");
        assert_eq!(common_type(&[&int(), &text], Minted::Literal), None);
    }

    #[test]
    fn wrapping_the_element_in_the_cardinality_gives_the_type() {
        let types = [
            int(),
            int().wrap(&[optional_axis()]),
            optional(int()).wrap(&[axis(), optional_axis()]),
        ];

        for nql_type in types {
            let element = nql_type.element().clone();

            assert_eq!(element.wrap(&nql_type.cardinality()), nql_type);
            assert_eq!(nql_type.depth(), nql_type.cardinality().len());
        }
    }

    #[test]
    fn the_element_is_under_every_list_level() {
        let nql_type = optional(int()).wrap(&[axis(), optional_axis()]);
        let kind = nql_type.element_kind();

        assert_eq!(nql_type.element(), &optional(int()));
        assert_eq!(kind.to_kind(), int().kind);
        assert_eq!(struct_of(&[]).element_kind().to_kind(), struct_of(&[]).kind);
    }

    #[test]
    #[should_panic(expected = "the element is 'int', not a struct")]
    fn a_primitive_element_is_not_a_struct() {
        int().wrap(&[axis()]).struct_element();
    }

    #[test]
    fn a_deeply_shared_type_is_cheap_to_clone_compare_and_read() {
        // Both fields have the type of the step before, so a copy of the last
        // step would hold 2^64 ints. `assert!` rather than `assert_eq!`, which
        // would write the type out on failure.
        let mut steps = vec![int()];
        for step in 0..64 {
            let fields = [("a", steps[step].clone()), ("b", steps[step].clone())];
            steps.push(struct_of(&fields));
        }
        let deep = steps[64].clone();
        let a = axis();
        let listed = deep.clone().wrap(std::slice::from_ref(&a));

        assert!(deep == steps[64]);
        assert!(deep.same_apart_from_alignments(&steps[64]));
        assert!(listed.strip(1) == &deep);
        assert!(listed.element_kind() == deep.element_kind());
        let read = effective_field_type(&deep, &listed);
        assert!(read == listed);
        assert!(relative_field_type(&read, &[a]) == deep);
        assert!(listed.optional_at(1).present_at(1) == listed);
    }

    #[test]
    fn stripping_removes_the_first_levels() {
        let nql_type = optional(int()).wrap(&[axis(), optional_axis()]);

        for depth in 0..3 {
            let stripped = nql_type.strip(depth).clone();

            assert_eq!(stripped.depth(), 2 - depth);
            assert_eq!(stripped.wrap(&nql_type.cardinality()[..depth]), nql_type);
        }
    }

    #[test]
    #[should_panic(expected = "depth 2 is past the list levels")]
    fn stripping_past_the_last_list_panics() {
        int().wrap(&[axis()]).strip(2);
    }

    #[test]
    fn wrapping_puts_the_cardinality_outside_the_types_own_levels() {
        let (outer, inner) = (optional_axis(), axis());
        let nql_type = int().wrap(std::slice::from_ref(&inner));

        assert_eq!(
            nql_type.wrap(std::slice::from_ref(&outer)),
            int().wrap(&[outer, inner])
        );
    }

    #[test]
    fn alignments_are_those_of_the_axes_then_of_the_struct_fields() {
        let (outer, inner) = (axis(), optional_axis());
        let xs = int().wrap(std::slice::from_ref(&inner));
        let rows = struct_of(&[("xs", xs)]).wrap(std::slice::from_ref(&outer));

        assert_eq!(rows.alignments(), [outer.alignment, inner.alignment]);
        assert_eq!(struct_of(&[]).alignments(), []);
    }

    /// The alignment of each first list of `nql_type`.
    fn first_alignments(nql_type: &NqlType) -> Vec<Alignment> {
        let lists = nql_type.first_lists().into_iter();
        lists
            .map(|list| list.cardinality()[0].alignment.clone())
            .collect()
    }

    #[test]
    fn a_list_is_its_own_first_list() {
        let (a, b) = (optional_axis(), axis());
        let ints = int().wrap(&[a, b.clone()]);

        let fresh = ints.with_fresh_first_lists(Minted::Picked).cardinality();

        assert_eq!(ints.first_lists(), [&ints]);
        assert!(int().first_lists().is_empty());
        assert_eq!(fresh[0].alignment.origin(), &Origin::Minted(Minted::Picked));
        assert!(fresh[0].optional);
        // The inner axis keeps its alignment.
        assert_eq!(fresh[1], b);
    }

    #[test]
    fn a_struct_has_a_first_list_on_each_path() {
        let (xs, ys, inner) = (axis(), axis(), axis());
        let lists = |xs: &Axis, ys: &Axis, rows: &Axis, inner: &Axis, deep: &Axis| {
            let info = struct_of(&[("ys", int().wrap(std::slice::from_ref(ys)))]);
            let deep = struct_of(&[("deep", int().wrap(std::slice::from_ref(deep)))]);
            struct_of(&[
                ("xs", int().wrap(&[xs.clone(), inner.clone()])),
                ("info", optional(info)),
                ("rows", deep.wrap(std::slice::from_ref(rows))),
                ("n", int()),
            ])
        };
        // `xs` and `rows` share an alignment.
        let old = lists(&xs, &ys, &xs, &inner, &ys);

        let fresh = old.with_fresh_first_lists(Minted::Picked);

        assert_eq!(
            first_alignments(&old),
            [&xs, &ys, &xs].map(|a| a.alignment.clone())
        );
        let [new_xs, new_ys, new_rows] = first_alignments(&fresh)
            .try_into()
            .expect("there are three first lists");
        assert_eq!(new_xs, new_rows);
        assert_ne!(new_xs, new_ys);
        for alignment in [&new_xs, &new_ys] {
            assert_eq!(alignment.origin(), &Origin::Minted(Minted::Picked));
            assert!(!has_alignment(&[xs.clone(), ys.clone()], alignment));
        }
        // What is inside a first list keeps its alignments.
        let new_axis = |alignment| Axis {
            alignment,
            optional: false,
        };
        let (new_xs, new_ys) = (new_axis(new_xs), new_axis(new_ys));
        assert_eq!(fresh, lists(&new_xs, &new_ys, &new_xs, &inner, &ys));
    }
}
