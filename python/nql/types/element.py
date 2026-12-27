"""What an NQL type is: a primitive, a struct or a list."""

from __future__ import annotations

from dataclasses import dataclass
from typing import TYPE_CHECKING

if TYPE_CHECKING:
    from nql.types.cardinality import Alignment
    from nql.types.type import NqlType


@dataclass(frozen=True)
class PrimitiveType:
    """A primitive type: `bool` or `type`, which the language declares, or
    one a type catalog declares (`nql/types/catalog.py`). Two primitives are
    the same exactly when their names are: a type catalog's names are unique
    and never the language's."""

    name: str


# The primitives the language declares. A filter's predicate is a `bool`;
# a value of type `type` is a type, such as the value of the name `int`.
BOOL = PrimitiveType("bool")
TYPE = PrimitiveType("type")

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


@dataclass(frozen=True)
class ListType:
    """A list: the alignment of its lists (docs/implementation/alignments.md),
    and the type of each item it holds: its immediate children."""

    alignment: Alignment
    item: NqlType


# What a type is, apart from whether it may be null.
type Kind = ScalarType | StructType | ListType

# What is under all of a type's list levels.
type ElementType = ScalarType | StructType
