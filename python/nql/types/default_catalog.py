"""The default type catalog, which the test catalogs and the playground use:
`int`, `float`, `text` and `timestamp`, and `int -> float` declared implicit."""

from nql.types import PrimitiveType
from nql.types.catalog import Conversion, TypeCatalog
from nql.values import Value

INT = PrimitiveType("int")
FLOAT = PrimitiveType("float")
TEXT = PrimitiveType("text")
TIMESTAMP = PrimitiveType("timestamp")


def _int_to_float(value: Value) -> Value:
    """The nearest float; an int beyond the range of a float raises
    OverflowError."""
    assert type(value) is int, f"int -> float of {value!r}"
    return float(value)


TYPE_CATALOG = TypeCatalog(
    primitives=(INT, FLOAT, TEXT, TIMESTAMP),
    # Declared implicit although it loses precision above 2^53 (decision 1
    # of docs/2026-12-05 type catalog and casts.md).
    conversions=(Conversion(INT, FLOAT, implicit=True, apply=_int_to_float),),
    int_literal=INT,
    float_literal=FLOAT,
    string_literal=TEXT,
)
