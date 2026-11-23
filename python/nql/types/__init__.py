from __future__ import annotations

from dataclasses import dataclass, field

from nql.types.cardinality import (
    Alignment,
    Axis,
    Cardinality,
    Minted,
    same_alignment,
    same_cardinality,
)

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


def with_fresh_nested_lists(element: ElementType, minted: Minted) -> ElementType:
    """`element` with a fresh alignment, minted as `minted`, for the first
    axis of each of its nested list fields, through struct fields that are
    not lists. An operator that moves an element away from the axis that
    owns its nested lists mints these (docs/alignment-identity.md)."""
    match element:
        case StructType(fields=fields):
            return StructType(
                fields=tuple(
                    FieldDef(f.name, _with_fresh_first_axis(f.field_type, minted)) for f in fields
                )
            )
        case _:
            return element


def _with_fresh_first_axis(field_type: NqlType, minted: Minted) -> NqlType:
    if not field_type.cardinality:
        return NqlType(
            with_fresh_nested_lists(field_type.element, minted), (), optional=field_type.optional
        )
    first, *rest = field_type.cardinality
    fresh = Axis(Alignment(minted), optional=first.optional)
    return NqlType(field_type.element, (fresh, *rest), optional=field_type.optional)


def has_fresh_nested_lists(original: ElementType, fresh: ElementType, minted: Minted) -> bool:
    """Whether `fresh` is `original` as `with_fresh_nested_lists` makes it:
    the same element, but each nested list field's first axis has a new
    alignment minted as `minted`."""
    match original, fresh:
        case StructType(fields=original_fields), StructType(fields=fresh_fields):
            return len(original_fields) == len(fresh_fields) and all(
                o.name == f.name and _has_fresh_first_axis(o.field_type, f.field_type, minted)
                for o, f in zip(original_fields, fresh_fields, strict=True)
            )
        case _:
            return original == fresh


def _has_fresh_first_axis(original: NqlType, fresh: NqlType, minted: Minted) -> bool:
    if original.optional != fresh.optional or len(original.cardinality) != len(fresh.cardinality):
        return False
    if not original.cardinality:
        return has_fresh_nested_lists(original.element, fresh.element, minted)
    original_first, fresh_first = original.cardinality[0], fresh.cardinality[0]
    return (
        fresh_first.alignment.origin is minted
        and not same_alignment(original_first.alignment, fresh_first.alignment)
        and fresh_first.optional == original_first.optional
        and same_cardinality(original.cardinality[1:], fresh.cardinality[1:])
        and same_element(original.element, fresh.element)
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


# --- Scalar types -----------------------------------------------------------


@dataclass(frozen=True)
class IntType:
    pass


@dataclass(frozen=True)
class TextType:
    pass


@dataclass(frozen=True)
class FloatType:
    pass


@dataclass(frozen=True)
class BoolType:
    pass


@dataclass(frozen=True)
class TimestampType:
    pass


type ScalarType = IntType | TextType | FloatType | BoolType | TimestampType


# --- Composite types --------------------------------------------------------


@dataclass(frozen=True)
class FieldDef:
    name: str
    field_type: NqlType


@dataclass(frozen=True)
class StructType:
    fields: tuple[FieldDef, ...]

    def has_field(self, name: str) -> bool:
        return any(f.name == name for f in self.fields)

    def get_field(self, name: str) -> FieldDef:
        for f in self.fields:
            if f.name == name:
                return f
        raise KeyError(name)


type ElementType = ScalarType | StructType


@dataclass(frozen=True)
class NqlType:
    """An element type at a cardinality. `optional` says whether the element
    may be null; whether a list may be null is its axis's (`Axis.optional`).
    `list(int?)` is `NqlType(IntType(), (Axis(A, optional=False),),
    optional=True)`, and `list(int)?` is `NqlType(IntType(),
    (Axis(A, optional=True),), optional=False)`. In `nql/`, compare
    alignments, axes, cardinalities and types with `same_alignment`,
    `same_axis`, `same_cardinality`, `same_element` and `same_type`, so that
    what makes two alignments the same is decided in one place."""

    element: ElementType
    cardinality: Cardinality = ()
    optional: bool = field(kw_only=True)


def optional_at(nql_type: NqlType, depth: int) -> bool:
    """Whether the value `depth` levels in, one per row of a context of
    length `depth`, may be null: the list along axis `depth`, or past the
    last axis the element."""
    if depth < len(nql_type.cardinality):
        return nql_type.cardinality[depth].optional
    return nql_type.optional


def optional_from(nql_type: NqlType, depth: int) -> bool:
    """Whether anything `depth` levels in or deeper may be null: a list along
    axis `depth` or a later one, or the element."""
    return nql_type.optional or any(axis.optional for axis in nql_type.cardinality[depth:])


def struct_element(t: NqlType) -> StructType:
    """The element of `t`, which must be a struct."""
    assert isinstance(t.element, StructType)
    return t.element
