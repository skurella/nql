from __future__ import annotations

from dataclasses import dataclass, replace

# --- Cardinality ------------------------------------------------------------


@dataclass(eq=False)
class Alignment:
    pass


type Cardinality = tuple[Alignment, ...]


def same_alignment(a: Alignment, b: Alignment) -> bool:
    return a is b


def same_cardinality(a: Cardinality, b: Cardinality) -> bool:
    return len(a) == len(b) and all(same_alignment(x, y) for x, y in zip(a, b, strict=True))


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
    return same_element(a.element, b.element) and same_cardinality(a.cardinality, b.cardinality)


def effective_field_type(field_type: NqlType, struct_cardinality: Cardinality) -> NqlType:
    """The effective type of a field whose relative type is `field_type`,
    read from a struct at `struct_cardinality`: `struct_cardinality` followed
    by `field_type`'s own cardinality. Plain concatenation: no shared leading
    part is absorbed, so an alignment may repeat (`(C, C)`). Paired with
    `relative_field_type`, its inverse."""
    if not struct_cardinality:
        return field_type
    return replace(field_type, cardinality=struct_cardinality + field_type.cardinality)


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
    """An element type at a cardinality. In `nql/`, compare alignments,
    cardinalities and types with `same_alignment`, `same_cardinality`,
    `same_element` and `same_type`, so that what makes two alignments the
    same is decided in one place."""

    element: ElementType
    cardinality: Cardinality = ()


def struct_element(t: NqlType) -> StructType:
    """The element of `t`, which must be a struct."""
    assert isinstance(t.element, StructType)
    return t.element
