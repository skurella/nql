from __future__ import annotations

from dataclasses import dataclass, replace

# --- Cardinality ------------------------------------------------------------


@dataclass(eq=False)
class Alignment:
    pass


type Cardinality = tuple[Alignment, ...]


def lift_cardinality(t: NqlType, prefix: Cardinality) -> NqlType:
    """Compose `prefix ++ t.cardinality`. Used to convert a field's
    relative type (as stored in a FieldDef) to its effective type when
    reading through a producer of that prefix cardinality."""
    if not prefix:
        return t
    return replace(t, cardinality=prefix + t.cardinality)


def lower_cardinality(t: NqlType, prefix: Cardinality) -> NqlType:
    """Strip `prefix` from the start of `t.cardinality`. Used to convert
    a binding's effective type to its relative type before storing in a
    FieldDef under a struct of that prefix cardinality."""
    if not prefix:
        return t
    assert t.cardinality[: len(prefix)] == prefix
    return replace(t, cardinality=t.cardinality[len(prefix) :])


# --- Scalar types -----------------------------------------------------------


@dataclass(frozen=True)
class AbstractScalarType:
    cardinality: Cardinality = ()


@dataclass(frozen=True)
class IntType(AbstractScalarType):
    pass


@dataclass(frozen=True)
class TextType(AbstractScalarType):
    pass


@dataclass(frozen=True)
class FloatType(AbstractScalarType):
    pass


@dataclass(frozen=True)
class BoolType(AbstractScalarType):
    pass


@dataclass(frozen=True)
class TimestampType(AbstractScalarType):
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
    cardinality: Cardinality = ()

    def has_field(self, name: str) -> bool:
        return any(f.name == name for f in self.fields)

    def get_field(self, name: str) -> FieldDef:
        for f in self.fields:
            if f.name == name:
                return f
        raise KeyError(name)


type NqlType = ScalarType | StructType
