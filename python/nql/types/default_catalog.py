"""The default type catalog, which the test catalogs and the playground use:
`int`, `float`, `text` and `timestamp`, and `int -> float` declared implicit."""

from dataclasses import dataclass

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


TYPE_CATALOG = DefaultTypeCatalog(
    primitives=(INT, FLOAT, TEXT, TIMESTAMP),
    # Declared implicit although it loses precision above 2^53 (decision 1
    # of docs/2026-12-05 type catalog and casts.md).
    conversions=(Conversion(INT, FLOAT, implicit=True, apply=_int_to_float),),
)
