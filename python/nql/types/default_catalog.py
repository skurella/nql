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
    integer_literal=INT,
    float_literal=FLOAT,
    text_literal=TEXT,
)
