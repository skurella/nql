"""NQL types: an element at a cardinality, and comparing and composing them."""

from __future__ import annotations

from dataclasses import dataclass, field

from nql.types.cardinality import Axis, Cardinality, same_cardinality
from nql.types.element import ElementType, StructType


@dataclass(frozen=True)
class NqlType:
    """An element type at a cardinality. `optional` says whether the element
    may be null; whether a list may be null is its axis's (`Axis.optional`).
    `list(int?)` is `NqlType(default_catalog.INT, (Axis(A, optional=False),),
    optional=True)`, and `list(int)?` is `NqlType(default_catalog.INT,
    (Axis(A, optional=True),), optional=False)`. In `nql/`, compare
    alignments, axes, cardinalities and types with `same_alignment`,
    `same_axis`, `same_cardinality`, `same_element` and `same_type`, so that
    what makes two alignments the same is decided in one place."""

    element: ElementType
    cardinality: Cardinality = ()
    optional: bool = field(kw_only=True)


def struct_element(t: NqlType) -> StructType:
    """The element of `t`, which must be a struct."""
    assert isinstance(t.element, StructType)
    return t.element


# --- Comparing and composing types ----------------------------------------


def same_element(a: ElementType, b: ElementType) -> bool:
    """Equal scalars, or structs with the same field names in order and the
    same field types."""
    match a, b:
        case StructType(fields=a_fields), StructType(fields=b_fields):
            return len(a_fields) == len(b_fields) and all(
                x.name == y.name and same_type(x.field_type, y.field_type)
                for x, y in zip(a_fields, b_fields, strict=True)
            )
        case _:
            return a == b


def same_type(a: NqlType, b: NqlType) -> bool:
    return (
        same_element(a.element, b.element)
        and same_cardinality(a.cardinality, b.cardinality)
        and a.optional == b.optional
    )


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


# --- Types alike apart from alignments ---------------------------------------


def same_shape(a: NqlType, b: NqlType) -> bool:
    """Whether `a` and `b` are the same type apart from alignments and `?`:
    as many list levels, and equal primitives, or structs with the same
    field names in order whose fields have the same shape."""
    return _alike(a, b, compare_optional=False)


def same_type_apart_from_alignments(a: NqlType, b: NqlType) -> bool:
    """Whether `a` and `b` have the same shape and are optional at the same
    places: each list level, the element and each struct field's."""
    return _alike(a, b, compare_optional=True)


def _alike(a: NqlType, b: NqlType, *, compare_optional: bool) -> bool:
    if len(a.cardinality) != len(b.cardinality):
        return False
    if compare_optional:
        if a.optional != b.optional:
            return False
        for a_axis, b_axis in zip(a.cardinality, b.cardinality, strict=True):
            if a_axis.optional != b_axis.optional:
                return False
    match a.element, b.element:
        case StructType(fields=a_fields), StructType(fields=b_fields):
            if len(a_fields) != len(b_fields):
                return False
            for a_field, b_field in zip(a_fields, b_fields, strict=True):
                if a_field.name != b_field.name:
                    return False
                if not _alike(
                    a_field.field_type, b_field.field_type, compare_optional=compare_optional
                ):
                    return False
            return True
        case a_element, b_element:
            return a_element == b_element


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
