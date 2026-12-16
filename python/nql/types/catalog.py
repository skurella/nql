"""The type catalog: the primitive types other than the language's, the
conversions between primitives, how each primitive's values compare, and
the type and value of each literal form.
The LQP builder reads it beside the schema catalog and the function catalog."""

import typing
from abc import ABC, abstractmethod
from collections.abc import Callable
from dataclasses import dataclass
from typing import Any

from nql.types.element import BOOL, TYPE, ElementType, PrimitiveType, ScalarType
from nql.types.type import NqlType
from nql.values import Scalar, Value

# The literal forms whose type and value a type catalog gives: `3`, `3.0` and
# `"three"`. A `bool` literal is the language's.
type CatalogLiteralForm = typing.Literal["int", "float", "text"]

# Names no type catalog may declare: the language's own types.
RESERVED_NAMES = frozenset({BOOL.name, TYPE.name, "struct", "list"})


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
class Comparison:
    """How present values of `primitive` compare: two are equal when the
    values `compare_as` gives for them are, and, where the primitive is
    `ordered`, one comes before another when its `compare_as` value is the
    smaller (docs/language/operators.md). Equality and order are separate:
    a primitive may have equality without an order, and its order, where it
    has one, agrees with its equality. A primitive with no `Comparison` has
    neither. `compare_as` asserts that it gets a value of the primitive."""

    primitive: PrimitiveType
    compare_as: Callable[[Value], Any]
    ordered: bool


def _bool_compare_as(value: Value) -> Any:
    assert type(value) is bool, f"{value!r} is not a value of bool"
    return value


# The language's `bool` is ordered, `false` before `true`.
BOOL_COMPARISON = Comparison(BOOL, _bool_compare_as, ordered=True)


@dataclass(frozen=True)
class TypeCatalog(ABC):
    """The primitives a query's values can have besides `bool` and `type`,
    the conversions between primitives, how each primitive's values compare
    (`comparisons`, at most one per primitive), and the type and value of
    each literal form: `3`, `3.0` (also `.5`, `1e3`) and `"three"`. Each
    type catalog says by `literal` what its literals are."""

    primitives: tuple[PrimitiveType, ...]
    conversions: tuple[Conversion, ...]
    comparisons: tuple[Comparison, ...]

    def __post_init__(self) -> None:
        names = [primitive.name for primitive in self.primitives]
        assert len(names) == len(set(names)), f"a primitive is declared twice: {names}"
        reserved = RESERVED_NAMES.intersection(names)
        assert not reserved, f"reserved names declared as primitives: {sorted(reserved)}"

        # Each conversion is between declared primitives, and declared once.
        declared = (*self.primitives, BOOL)
        for conversion in self.conversions:
            for end in (conversion.source, conversion.target):
                assert end in declared, f"conversion end {end.name} is not declared"
        pairs = [(conversion.source, conversion.target) for conversion in self.conversions]
        assert len(pairs) == len(set(pairs)), "a conversion is declared twice"

        # Each comparison is of a declared primitive, and declared once.
        compared = [comparison.primitive for comparison in self.comparisons]
        for primitive in compared:
            assert primitive in self.primitives, f"comparison of {primitive.name} is not declared"
        assert len(compared) == len(set(compared)), "a comparison is declared twice"

    @abstractmethod
    def literal(self, form: CatalogLiteralForm, value: Scalar) -> tuple[NqlType, Scalar]:
        """The type and value of a literal written in `form`, whose value the
        parser read."""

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

    def comparison(self, primitive: PrimitiveType) -> Comparison | None:
        """How values of `primitive` compare, or None where they do not:
        `bool`'s is the language's, `type` has none, and a catalog's
        primitive has the one declared for it."""
        if primitive == BOOL:
            return BOOL_COMPARISON
        for comparison in self.comparisons:
            if comparison.primitive == primitive:
                return comparison
        return None
