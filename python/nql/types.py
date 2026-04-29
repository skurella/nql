from __future__ import annotations

from dataclasses import dataclass


# --- Cardinality ------------------------------------------------------------


@dataclass(eq=False)
class Alignment:
    pass


type Cardinality = tuple[Alignment, ...]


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
