from __future__ import annotations

from dataclasses import dataclass, replace

# --- Cardinality ------------------------------------------------------------


@dataclass(eq=False)
class Alignment:
    pass


type Cardinality = tuple[Alignment, ...]


def effective_field_type(field_type: NqlType, struct_cardinality: Cardinality) -> NqlType:
    """The effective type of a field whose relative type is `field_type`,
    read from a struct at `struct_cardinality`: `struct_cardinality` followed
    by `field_type`'s own cardinality. Plain concatenation: no shared leading
    part is absorbed, so an alignment may repeat (`(C, C)`). Paired with
    `relative_field_type`, its inverse."""
    if not struct_cardinality:
        return field_type
    return replace(field_type, cardinality=struct_cardinality + field_type.cardinality)


def relative_field_type(item_type: NqlType, struct_cardinality: Cardinality) -> NqlType:
    """The relative type of a field whose item, computed per row of a struct
    at `struct_cardinality`, has effective type `item_type`: `item_type` with
    `struct_cardinality` stripped from the start of its cardinality. Paired
    with `effective_field_type`, its inverse."""
    if not struct_cardinality:
        return item_type
    assert item_type.cardinality[: len(struct_cardinality)] == struct_cardinality
    return replace(item_type, cardinality=item_type.cardinality[len(struct_cardinality) :])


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
    element: ElementType
    cardinality: Cardinality = ()


def element_name(element: ElementType) -> str:
    """The name of an element type: `int`, `float`, `text`, `bool`,
    `timestamp` or `struct`."""
    match element:
        case IntType():
            return "int"
        case FloatType():
            return "float"
        case TextType():
            return "text"
        case BoolType():
            return "bool"
        case TimestampType():
            return "timestamp"
        case StructType():
            return "struct"


def struct_element(t: NqlType) -> StructType:
    """The element of `t`, which must be a struct."""
    assert isinstance(t.element, StructType)
    return t.element
