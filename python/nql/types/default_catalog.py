"""The default type catalog, which the test catalogs and the playground use:
`int`, `float`, `text` and `timestamp`, and `int -> float` declared implicit."""

import math
from dataclasses import dataclass

from nql.errors import ExecutionError
from nql.types.catalog import CatalogLiteralForm, Conversion, TypeCatalog
from nql.types.element import BOOL, PrimitiveType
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


def _float_to_int(value: Value) -> Value:
    """The int a float without a fraction equals; infinity, NaN and a float
    with a fraction do not convert."""
    assert type(value) is float, f"float -> int of {value!r}"
    is_whole = int(value) == value if math.isfinite(value) else False
    if is_whole:
        return int(value)
    raise ExecutionError(f"cannot cast {value!r} to int")


def _int_to_text(value: Value) -> Value:
    assert type(value) is int, f"int -> text of {value!r}"
    return str(value)


def _bool_to_text(value: Value) -> Value:
    assert type(value) is bool, f"bool -> text of {value!r}"
    return "true" if value else "false"


TYPE_CATALOG = DefaultTypeCatalog(
    primitives=(INT, FLOAT, TEXT, TIMESTAMP),
    # Declared implicit although it loses precision above 2^53.
    conversions=(
        Conversion(INT, FLOAT, implicit=True, apply=_int_to_float),
        Conversion(FLOAT, INT, implicit=False, apply=_float_to_int),
        Conversion(INT, TEXT, implicit=False, apply=_int_to_text),
        Conversion(BOOL, TEXT, implicit=False, apply=_bool_to_text),
    ),
)
