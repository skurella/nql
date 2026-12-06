"""The default type catalog, which the test catalogs and the playground use:
`int`, `float`, `text` and `timestamp`."""

from dataclasses import dataclass

from nql.types.catalog import CatalogLiteralForm, TypeCatalog
from nql.types.element import PrimitiveType
from nql.types.type import NqlType
from nql.values import Scalar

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


TYPE_CATALOG = DefaultTypeCatalog(primitives=(INT, FLOAT, TEXT, TIMESTAMP))
