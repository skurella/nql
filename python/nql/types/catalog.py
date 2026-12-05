"""The type catalog: the primitive types other than `bool`, the conversions
between primitives, and the type and value of each literal form
(docs/2026-12-05 type catalog and casts.md). The LQP builder reads it beside
the schema catalog and the function catalog, and the executor reads its
conversions."""

import typing
from collections.abc import Callable
from dataclasses import dataclass

from nql.types import BOOL, ElementType, NqlType, PrimitiveType, ScalarType
from nql.values import Scalar, Value

# The literal forms whose type and value a type catalog gives: `3`, `3.0` and
# `"three"`. A `bool` literal is the language's.
type CatalogLiteralForm = typing.Literal["int", "float", "string"]

# Names no type catalog may declare: the language's own types.
RESERVED_NAMES = frozenset({BOOL.name, "struct", "list"})


@dataclass(frozen=True)
class Conversion:
    """The declaration that a value of `source` can become a value of
    `target`. `apply` converts one value that is present and not an error
    value; where it does not convert, it raises ExecutionError (or Python's
    OverflowError), which gives an error value. `implicit` says whether the
    LQP builder may insert it as an implicit cast; otherwise only an explicit
    cast uses it."""

    source: ScalarType
    target: ScalarType
    implicit: bool
    apply: Callable[[Value], Value]

    def __post_init__(self) -> None:
        assert self.source != self.target, f"a conversion of {self.source.name} to itself"


@dataclass(frozen=True)
class TypeCatalog:
    """The primitives a query's values can have besides `bool`, the
    conversions between primitives, and the type and value of each literal
    form: `3`, `3.0` (also `.5`, `1e3`) and `"three"`."""

    primitives: tuple[PrimitiveType, ...]
    conversions: tuple[Conversion, ...]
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

        # Each conversion is between declared primitives, and declared once.
        declared = (*self.primitives, BOOL)
        for conversion in self.conversions:
            for end in (conversion.source, conversion.target):
                assert end in declared, f"conversion end {end.name} is not declared"
        pairs = [(conversion.source, conversion.target) for conversion in self.conversions]
        assert len(pairs) == len(set(pairs)), "a conversion is declared twice"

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

    def conversion(self, source: ScalarType, target: ScalarType) -> Conversion | None:
        """The conversion declared from `source` to `target`, implicit or
        not, or None."""
        for conversion in self.conversions:
            if (conversion.source, conversion.target) == (source, target):
                return conversion
        return None

    def implicit_conversion(self, source: ElementType, target: ElementType) -> Conversion | None:
        """The conversion declared implicit from `source` to `target`, or
        None: also where either is a struct, since conversions are between
        primitives."""
        match source, target:
            case PrimitiveType(), PrimitiveType():
                conversion = self.conversion(source, target)
            case _:
                return None
        if conversion is None:
            return None
        if not conversion.implicit:
            return None
        return conversion
