from __future__ import annotations

from dataclasses import dataclass, replace

# --- Cardinality ------------------------------------------------------------


@dataclass(eq=False)
class Alignment:
    pass


type Cardinality = tuple[Alignment, ...]


def effective_type(t: NqlType, parent: Cardinality) -> NqlType:
    """The effective type of a field whose relative type is `t`, read from a
    struct at `parent`: `parent` followed by `t`'s own cardinality. Plain
    concatenation: no shared leading part is absorbed, so an alignment may
    repeat (`(C, C)`)."""
    if not parent:
        return t
    return replace(t, cardinality=parent + t.cardinality)


def lower_cardinality(t: NqlType, prefix: Cardinality) -> NqlType:
    """Strip `prefix` from the start of `t.cardinality`: the inverse of
    `effective_type`. Converts an item's effective type, computed per row of
    a context `prefix`, to its relative type."""
    if not prefix:
        return t
    assert t.cardinality[: len(prefix)] == prefix
    return replace(t, cardinality=t.cardinality[len(prefix) :])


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


def struct_element(t: NqlType) -> StructType:
    """The element of `t`, which must be a struct."""
    assert isinstance(t.element, StructType)
    return t.element
