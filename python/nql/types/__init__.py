from __future__ import annotations

from dataclasses import dataclass, replace

from nql.types.cardinality import Cardinality, same_cardinality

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
    if not struct_type.optional:
        if not struct_type.cardinality:
            return field_type
        return replace(field_type, cardinality=struct_type.cardinality + field_type.cardinality)
    match field_type.cardinality:
        case (first, *rest):
            optional_first = replace(first, optional=True)
            return replace(
                field_type, cardinality=(*struct_type.cardinality, optional_first, *rest)
            )
        case _:
            return replace(field_type, cardinality=struct_type.cardinality, optional=True)


def relative_field_type(value_type: NqlType, struct_cardinality: Cardinality) -> NqlType:
    """The relative type of a field whose value, computed per row of a struct
    at `struct_cardinality`, has effective type `value_type`: `value_type`
    with `struct_cardinality` stripped from the start of its cardinality.
    Paired with `effective_field_type`, its inverse."""
    if not struct_cardinality:
        return value_type
    assert same_cardinality(value_type.cardinality[: len(struct_cardinality)], struct_cardinality)
    return replace(value_type, cardinality=value_type.cardinality[len(struct_cardinality) :])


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
    `list(int?)` is `NqlType(IntType(), (Axis(A),), optional=True)`, and
    `list(int)?` is `NqlType(IntType(), (Axis(A, optional=True),))`. In
    `nql/`, compare alignments, cardinalities and types with
    `same_alignment`, `same_cardinality`, `same_element` and `same_type`, so
    that what makes two alignments the same is decided in one place."""

    element: ElementType
    cardinality: Cardinality = ()
    optional: bool = False


def struct_element(t: NqlType) -> StructType:
    """The element of `t`, which must be a struct."""
    assert isinstance(t.element, StructType)
    return t.element
