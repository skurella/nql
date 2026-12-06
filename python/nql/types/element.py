"""The element of an NQL type: a primitive or a struct."""

from __future__ import annotations

from dataclasses import dataclass
from typing import TYPE_CHECKING

if TYPE_CHECKING:
    from nql.types.type import NqlType


@dataclass(frozen=True)
class PrimitiveType:
    """A primitive type: `bool`, which the language declares, or one a type
    catalog declares (`nql/types/catalog.py`). Two primitives are the same
    exactly when their names are: a type catalog's names are unique and
    never `bool`."""

    name: str


# The one primitive the language declares: a filter's predicate needs it.
BOOL = PrimitiveType("bool")

# The type of a cast target and of a conversion's ends.
type ScalarType = PrimitiveType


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
