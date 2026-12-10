"""The default type catalog, which the test catalogs and the playground use:
`int`, `float`, `text` and `timestamp`, and `int -> float` declared implicit."""

import math
from collections.abc import Callable
from dataclasses import dataclass
from typing import Any

from nql.types.catalog import CatalogLiteralForm, Conversion, TypeCatalog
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
    value the parser read.

    Orderings: ints and text by value (text by code point), `false` before
    `true`, timestamps as their text, and NaN after every float."""

    def literal(self, form: CatalogLiteralForm, value: Scalar) -> tuple[NqlType, Scalar]:
        match form:
            case "int":
                primitive = INT
            case "float":
                primitive = FLOAT
            case "text":
                primitive = TEXT
        return NqlType(primitive, optional=False), value

    def present_key(self, primitive: PrimitiveType) -> Callable[[Value], Any]:
        match primitive:
            case PrimitiveType(name="float"):
                return _float_key
            case _:
                return _value_itself


def _float_key(value: Value) -> Any:
    assert isinstance(value, float | int)
    return (2,) if math.isnan(value) else (1, value)


def _value_itself(value: Value) -> Any:
    return value


def _int_to_float(value: Value) -> Value:
    """The nearest float; an int beyond the range of a float raises
    OverflowError."""
    assert type(value) is int, f"int -> float of {value!r}"
    return float(value)


TYPE_CATALOG = DefaultTypeCatalog(
    primitives=(INT, FLOAT, TEXT, TIMESTAMP),
    # Declared implicit although it loses precision above 2^53.
    conversions=(Conversion(INT, FLOAT, implicit=True, apply=_int_to_float),),
)
