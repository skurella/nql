"""The type catalog: the primitive types other than `bool`, and the type and
value of each literal form (docs/2026-12-05 type catalog and casts.md). The
LQP builder reads it beside the schema catalog and the function catalog."""

import typing
from abc import ABC, abstractmethod
from dataclasses import dataclass

from nql.types.element import BOOL, PrimitiveType
from nql.types.type import NqlType
from nql.values import Scalar

# The literal forms whose type and value a type catalog gives: `3`, `3.0` and
# `"three"`. A `bool` literal is the language's.
type CatalogLiteralForm = typing.Literal["int", "float", "text"]

# Names no type catalog may declare: the language's own types.
RESERVED_NAMES = frozenset({BOOL.name, "struct", "list"})


@dataclass(frozen=True)
class TypeCatalog(ABC):
    """The primitives a query's values can have besides `bool`, and the type
    and value of each literal form: `3`, `3.0` (also `.5`, `1e3`) and
    `"three"`. Each type catalog says by `literal` what its literals are."""

    primitives: tuple[PrimitiveType, ...]

    def __post_init__(self) -> None:
        names = [primitive.name for primitive in self.primitives]
        assert len(names) == len(set(names)), f"a primitive is declared twice: {names}"
        reserved = RESERVED_NAMES.intersection(names)
        assert not reserved, f"reserved names declared as primitives: {sorted(reserved)}"

    @abstractmethod
    def literal(self, form: CatalogLiteralForm, value: Scalar) -> tuple[NqlType, Scalar]:
        """The type and value of a literal written in `form`, whose value the
        parser read."""
