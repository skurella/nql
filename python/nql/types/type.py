"""NQL types: an element at a cardinality, and comparing and composing them."""

from __future__ import annotations

from collections.abc import Sequence
from dataclasses import dataclass, field

from nql.types.cardinality import (
    Alignment,
    Axis,
    Cardinality,
    Minted,
    same_cardinality,
)
from nql.types.element import ElementType, FieldDef, StructType


@dataclass(frozen=True)
class NqlType:
    """An element type at a cardinality. `optional` says whether the element
    may be null; whether a list may be null is its axis's (`Axis.optional`).
    `list(int?)` is `NqlType(default_catalog.INT, (Axis(A, optional=False),),
    optional=True)`, and `list(int)?` is `NqlType(default_catalog.INT,
    (Axis(A, optional=True),), optional=False)`. In `nql/`, compare
    alignments, axes, cardinalities and types with `same_alignment`,
    `same_axis`, `same_cardinality`, `same_kind` and `same_type`, so that
    what makes two alignments the same is decided in one place."""

    element: ElementType
    cardinality: Cardinality = ()
    optional: bool = field(kw_only=True)


def struct_element(t: NqlType) -> StructType:
    """The struct under all of `t`'s outer list levels, which must be one."""
    kind = element_kind(t)
    assert isinstance(kind, StructType)
    return kind


# --- The axis view ----------------------------------------------------------


def cardinality_of(nql_type: NqlType) -> Cardinality:
    """The axes of `nql_type`'s outer list levels, outermost first."""
    return nql_type.cardinality


def element_of(nql_type: NqlType) -> NqlType:
    """`nql_type` under all its outer list levels: not a list."""
    return NqlType(nql_type.element, optional=nql_type.optional)


def element_kind(nql_type: NqlType) -> ElementType:
    """The primitive or struct under all of `nql_type`'s outer list levels."""
    return nql_type.element


def strip(nql_type: NqlType, depth: int) -> NqlType:
    """`nql_type` under its first `depth` list levels; it has at least
    `depth`."""
    assert 0 <= depth <= len(nql_type.cardinality), f"depth {depth} is past {nql_type}"
    return NqlType(nql_type.element, nql_type.cardinality[depth:], optional=nql_type.optional)


def wrap(nql_type: NqlType, cardinality: Cardinality) -> NqlType:
    """`nql_type` inside one list level per axis of `cardinality`, outermost
    first: `strip`'s inverse."""
    return NqlType(
        nql_type.element, (*cardinality, *nql_type.cardinality), optional=nql_type.optional
    )


# --- Comparing and composing types ----------------------------------------


def same_kind(
    a: ElementType, b: ElementType, *, alignments: bool = True, optional: bool = True
) -> bool:
    """Equal scalars, or structs with the same field names in order and the
    same field types, compared as `same_type` compares them."""
    match a, b:
        case StructType(fields=a_fields), StructType(fields=b_fields):
            return len(a_fields) == len(b_fields) and all(
                x.name == y.name
                and same_type(x.field_type, y.field_type, alignments=alignments, optional=optional)
                for x, y in zip(a_fields, b_fields, strict=True)
            )
        case _:
            return a == b


def same_type(a: NqlType, b: NqlType, *, alignments: bool = True, optional: bool = True) -> bool:
    """Whether `a` and `b` are the same type: as many list levels, and the same
    element. Without `alignments`, their alignments, struct fields' included,
    may differ; without `optional`, so may whether each list level, the
    element and each struct field are optional."""
    if not same_kind(a.element, b.element, alignments=alignments, optional=optional):
        return False
    if not same_cardinality(a.cardinality, b.cardinality, alignments=alignments, optional=optional):
        return False
    element_optional_differs = optional and a.optional != b.optional
    return not element_optional_differs


def common_type(types: Sequence[NqlType], origin: Minted) -> NqlType | None:
    """The type all of `types` have, or None if there is none: they must be
    the same type apart from alignments and `?`. It is optional wherever one
    of them is (each list level, the element and each struct field's), with
    a fresh alignment minted as `origin` for every axis, those of struct
    fields included."""
    # The types must be alike apart from alignments and `?`.
    first = types[0]
    for other in types[1:]:
        if not same_type(first, other, alignments=False, optional=False):
            return None

    # A fresh alignment per axis, optional where a list there may be null.
    cardinality = tuple(
        Axis(Alignment(origin), optional=any(t.cardinality[level].optional for t in types))
        for level in range(len(first.cardinality))
    )

    # The element, and each struct field's common type.
    element: ElementType
    match first.element:
        case StructType(fields=fields):
            common_fields: list[FieldDef] = []
            for index, field_def in enumerate(fields):
                field_types = [struct_element(t).fields[index].field_type for t in types]
                field_type = common_type(field_types, origin)
                assert field_type is not None, "fields of the same shape have a common type"
                common_fields.append(FieldDef(field_def.name, field_type))
            element = StructType(fields=tuple(common_fields))
        case primitive:
            element = primitive
    return NqlType(element, cardinality, optional=any(t.optional for t in types))


def effective_field_type(field_type: NqlType, struct_type: NqlType) -> NqlType:
    """The effective type of a field whose relative type is `field_type`,
    read from a struct of type `struct_type`: the struct's cardinality
    followed by `field_type`'s own. Plain concatenation: no shared leading
    part is absorbed, so an alignment may repeat (`(C, C)`). Reading a field
    of a null struct gives null, so where the struct is optional, so is the
    field's first level: its outermost list, or the field itself. Paired
    with `relative_field_type`, its inverse when the struct is not
    optional."""
    field_cardinality = field_type.cardinality
    element_optional = field_type.optional
    # Reading a field of a null struct gives null: the field's first level,
    # its outermost list or the field itself, becomes optional.
    if struct_type.optional:
        if field_cardinality:
            first, *rest = field_cardinality
            field_cardinality = (Axis(first.alignment, optional=True), *rest)
        else:
            element_optional = True
    return NqlType(
        field_type.element,
        (*struct_type.cardinality, *field_cardinality),
        optional=element_optional,
    )


def relative_field_type(value_type: NqlType, struct_cardinality: Cardinality) -> NqlType:
    """The relative type of a field whose value, computed per row of a struct
    at `struct_cardinality`, has effective type `value_type`: `value_type`
    with `struct_cardinality` stripped from the start of its cardinality.
    Paired with `effective_field_type`, its inverse."""
    depth = len(struct_cardinality)
    assert same_cardinality(value_type.cardinality[:depth], struct_cardinality)
    return NqlType(value_type.element, value_type.cardinality[depth:], optional=value_type.optional)


# --- Optional values ---------------------------------------------------------


def is_optional_at(nql_type: NqlType, depth: int) -> bool:
    """Whether the value `depth` levels in, one per row of a context of
    length `depth`, may be null: the list along axis `depth`, or past the
    last axis the element."""
    assert 0 <= depth <= len(nql_type.cardinality), f"depth {depth} is past {nql_type}"
    if depth == len(nql_type.cardinality):
        return nql_type.optional
    return nql_type.cardinality[depth].optional


def is_optional_from(nql_type: NqlType, depth: int) -> bool:
    """Whether anything `depth` levels in or deeper may be null: a list along
    axis `depth` or a later one, or the element."""
    return nql_type.optional or any(axis.optional for axis in nql_type.cardinality[depth:])


def present_at(nql_type: NqlType, depth: int) -> NqlType:
    """`nql_type` with the value `depth` levels in present: the list along
    axis `depth`, or past the last axis the element, is not optional."""
    assert 0 <= depth <= len(nql_type.cardinality), f"depth {depth} is past {nql_type}"
    if depth == len(nql_type.cardinality):
        return NqlType(nql_type.element, nql_type.cardinality, optional=False)
    axis = nql_type.cardinality[depth]
    cardinality = (
        *nql_type.cardinality[:depth],
        Axis(axis.alignment, optional=False),
        *nql_type.cardinality[depth + 1 :],
    )
    return NqlType(nql_type.element, cardinality, optional=nql_type.optional)
