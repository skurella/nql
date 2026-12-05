"""The type catalog: the primitive types other than `bool`, and the type and
value of each literal form (docs/2026-12-05 type catalog and casts.md). The
LQP builder reads it beside the schema catalog and the function catalog."""

import typing
from dataclasses import dataclass

from nql.types import BOOL, NqlType, PrimitiveType
from nql.values import Scalar

# The literal forms whose type and value a type catalog gives: `3`, `3.0` and
# `"three"`. A `bool` literal is the language's.
type CatalogLiteralForm = typing.Literal["int", "float", "string"]

# Names no type catalog may declare: the language's own types.
RESERVED_NAMES = frozenset({BOOL.name, "struct", "list"})


@dataclass(frozen=True)
class TypeCatalog:
    """The primitives a query's values can have besides `bool`, and the type
    and value of each literal form: `3`, `3.0` (also `.5`, `1e3`) and `"three"`."""

    primitives: tuple[PrimitiveType, ...]
    int_literal: PrimitiveType
    float_literal: PrimitiveType
    string_literal: PrimitiveType

    def __post_init__(self) -> None:
        names = [primitive.name for primitive in self.primitives]
        assert len(names) == len(set(names)), f"a primitive is declared twice: {names}"
        reserved = RESERVED_NAMES.intersection(names)
        assert not reserved, f"reserved names declared as primitives: {sorted(reserved)}"
        for literal in (self.int_literal, self.float_literal, self.string_literal):
            assert literal in self.primitives, f"literal type {literal.name} is not declared"

    def literal(self, form: CatalogLiteralForm, value: Scalar) -> tuple[NqlType, Scalar]:
        """The type and value of a literal written in `form`, whose value the
        parser read. The value is kept as the parser read it."""
        match form:
            case "int":
                primitive = self.int_literal
            case "float":
                primitive = self.float_literal
            case "string":
                primitive = self.string_literal
        return NqlType(primitive, optional=False), value
