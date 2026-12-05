"""The type catalog: the primitive types other than `bool`, and the type and
value of each literal form (docs/2026-12-05 type catalog and casts.md). The
LQP builder reads it beside the schema catalog and the function catalog."""

import typing
from dataclasses import dataclass

from nql.types import BOOL, PrimitiveType

# The literal forms whose type a type catalog gives: `3`, `3.0` and
# `"three"`. A `bool` literal is the language's.
type CatalogLiteralForm = typing.Literal["int", "float", "string"]

# The value of a literal as the parser read it.
type LiteralValue = int | float | str | bool

# Names no type catalog may declare: the language's own types.
RESERVED_NAMES = frozenset({BOOL.name, "struct", "list"})


@dataclass(frozen=True)
class TypeCatalog:
    """The primitives a query's values can have besides `bool`, and the type
    of each literal form: `3`, `3.0` (also `.5`, `1e3`) and `"three"`."""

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

    def literal(
        self, form: CatalogLiteralForm, value: LiteralValue
    ) -> tuple[PrimitiveType, LiteralValue]:
        """The type and value of a literal written in `form`, whose value the
        parser read. The default type catalog keeps that value as it is."""
        match form:
            case "int":
                return self.int_literal, value
            case "float":
                return self.float_literal, value
            case "string":
                return self.string_literal, value
