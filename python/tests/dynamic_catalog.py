"""A catalog with dynamic values (docs/2026-11-28 semi-structured.md): the
same JSON file as `events`, a list of dynamic values, and as `doc`, one
dynamic value."""

from nql.catalog import SchemaCatalog
from nql.types import DynamicType, NqlType
from nql.types.cardinality import Alignment, Axis, CatalogEntry
from nql.values import Value

__test__ = False

EVENTS: list[Value] = [
    {"id": 1, "user": {"name": "Ann", "age": 34}, "tags": ["new", "vip"], "amount": 10},
    {"id": 2, "user": {"name": "Bob"}, "tags": "vip", "amount": "12.5"},
    {"id": 3, "user": None, "amount": None},
    {"id": 4, "user": {"name": "Cy", "age": "41"}, "tags": [], "amount": [3, 4]},
]


def build_dynamic_catalog() -> SchemaCatalog:
    catalog = SchemaCatalog()
    events_axis = Axis(Alignment(CatalogEntry("events")), optional=False)
    catalog.register("events", NqlType(DynamicType(), (events_axis,), optional=False), EVENTS)
    catalog.register("doc", NqlType(DynamicType(), optional=False), EVENTS)
    return catalog
