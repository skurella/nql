from __future__ import annotations

from dataclasses import dataclass, field

from nql.types.cardinality import Axis, Cardinality, same_cardinality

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


def same_shape(a: ElementType, b: ElementType) -> bool:
    """Like `same_element`, but list fields may have any alignments: the
    same field names in order, and field types with the same elements, the
    same number of axes and the same optional flags."""
    match a, b:
        case StructType(fields=a_fields), StructType(fields=b_fields):
            return len(a_fields) == len(b_fields) and all(
                x.name == y.name and _same_type_shape(x.field_type, y.field_type)
                for x, y in zip(a_fields, b_fields, strict=True)
            )
        case _:
            return a == b


def _same_type_shape(a: NqlType, b: NqlType) -> bool:
    return (
        same_shape(a.element, b.element)
        and [axis.optional for axis in a.cardinality] == [axis.optional for axis in b.cardinality]
        and a.optional == b.optional
    )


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


@dataclass(frozen=True)
class DynamicType:
    """Any JSON value but null: a number, a text, a bool, an array or an
    object, whose shape is known only at run time. Its fields and elements
    are read by steps; anything else needs a cast. A dynamic value is one
    element: a JSON array in it adds no axis (an axis comes only from a cast
    to a list)."""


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


type ElementType = ScalarType | StructType | DynamicType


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


def with_optional_at(nql_type: NqlType, depth: int, *, optional: bool) -> NqlType:
    """`nql_type` with the value `depth` levels in optional or present: the
    list along axis `depth`, or past the last axis the element."""
    if depth < len(nql_type.cardinality):
        axis = nql_type.cardinality[depth]
        cardinality = (
            *nql_type.cardinality[:depth],
            Axis(axis.alignment, optional=optional),
            *nql_type.cardinality[depth + 1 :],
        )
        return NqlType(nql_type.element, cardinality, optional=nql_type.optional)
    return NqlType(nql_type.element, nql_type.cardinality, optional=optional)


def optional_from(nql_type: NqlType, depth: int) -> bool:
    """Whether anything `depth` levels in or deeper may be null: a list along
    axis `depth` or a later one, or the element."""
    return nql_type.optional or any(axis.optional for axis in nql_type.cardinality[depth:])


def struct_element(t: NqlType) -> StructType:
    """The element of `t`, which must be a struct."""
    assert isinstance(t.element, StructType)
    return t.element


def cast_output_type(operand_type: NqlType, target: NqlType, *, cast_if: bool) -> NqlType:
    """The type of a cast of each element of `operand_type` to `target`, a
    type relative to one element: the target after the operand's axes. A
    cast if gives null where the cast would fail: the outermost level of
    the target, a list or the element itself, is optional."""
    if cast_if:
        target = with_optional_at(target, 0, optional=True)
    return NqlType(
        target.element, (*operand_type.cardinality, *target.cardinality), optional=target.optional
    )
