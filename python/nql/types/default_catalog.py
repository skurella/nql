"""The default type catalog, which the test catalogs and the playground use:
`int`, `float`, `text` and `timestamp`."""

from nql.types import PrimitiveType
from nql.types.catalog import TypeCatalog

INT = PrimitiveType("int")
FLOAT = PrimitiveType("float")
TEXT = PrimitiveType("text")
TIMESTAMP = PrimitiveType("timestamp")

TYPE_CATALOG = TypeCatalog(
    primitives=(INT, FLOAT, TEXT, TIMESTAMP),
    int_literal=INT,
    float_literal=FLOAT,
    string_literal=TEXT,
)
