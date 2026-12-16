"""The default type catalog, which the test catalogs and the playground use:
`int`, `float`, `text` and `timestamp`, `int -> float` declared implicit, and
each of them ordered: ints and floats by value, NaN after every other float
and equal to itself; text by code point; timestamps in time order."""

import math
from collections.abc import Callable
from dataclasses import dataclass
from datetime import UTC, datetime
from typing import Any

from nql.types.catalog import CatalogLiteralForm, Comparison, Conversion, TypeCatalog
from nql.types.element import PrimitiveType
from nql.types.type import NqlType
from nql.values import Scalar, Value

INT = PrimitiveType("int")
FLOAT = PrimitiveType("float")
TEXT = PrimitiveType("text")
TIMESTAMP = PrimitiveType("timestamp")


@dataclass(frozen=True)
class DefaultTypeCatalog(TypeCatalog):
    """`3` is an `int`, `3.0` a `float` and `"three"` a `text`, each with the
    value the parser read."""

    def literal(self, form: CatalogLiteralForm, value: Scalar) -> tuple[NqlType, Scalar]:
        match form:
            case "int":
                primitive = INT
            case "float":
                primitive = FLOAT
            case "text":
                primitive = TEXT
        return NqlType(primitive, optional=False), value


def _int_to_float(value: Value) -> Value:
    """The nearest float; an int beyond the range of a float raises
    OverflowError."""
    assert type(value) is int, f"int -> float of {value!r}"
    return float(value)


def _itself(value_class: type) -> Callable[[Value], Any]:
    """A value of `value_class` compared as itself."""

    def compare_as(value: Value) -> Any:
        assert type(value) is value_class, f"{value!r} is not a value of {value_class.__name__}"
        return value

    return compare_as


def _float_compare_as(value: Value) -> Any:
    """A float by value, NaN after every other float, infinity included, and
    equal to itself: a total order."""
    assert type(value) is float, f"{value!r} is not a value of float"
    return (2,) if math.isnan(value) else (1, value)


def _timestamp_compare_as(value: Value) -> Any:
    """A timestamp, stored as ISO text, as the instant it names: in time
    order, whatever its offset and precision. One without an offset is
    taken to be in UTC."""
    assert type(value) is str, f"{value!r} is not a value of timestamp"
    instant = datetime.fromisoformat(value)
    if instant.tzinfo is None:
        return instant.replace(tzinfo=UTC)
    return instant


# Each primitive ordered.
_COMPARISONS = (
    Comparison(INT, _itself(int), ordered=True),
    Comparison(FLOAT, _float_compare_as, ordered=True),
    Comparison(TEXT, _itself(str), ordered=True),
    Comparison(TIMESTAMP, _timestamp_compare_as, ordered=True),
)

TYPE_CATALOG = DefaultTypeCatalog(
    primitives=(INT, FLOAT, TEXT, TIMESTAMP),
    # Declared implicit although it loses precision above 2^53.
    conversions=(Conversion(INT, FLOAT, implicit=True, apply=_int_to_float),),
    comparisons=_COMPARISONS,
)
