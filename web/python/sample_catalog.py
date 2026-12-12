"""The sample catalog the playground and tests/examples.test.mjs run
queries against. stage-assets stages it next to the nql package."""

from nql.catalog import SchemaCatalog
from nql.types.cardinality import Alignment, CatalogEntry
from nql.types.default_catalog import FLOAT, INT, TEXT
from nql.types.element import FieldDef, ListType, StructType
from nql.types.type import NqlType
from nql.values import Value

# The rows, hand-aligned for reading; ruff leaves them as written.
# fmt: off
CUSTOMERS: Value = [
    {
        "id": 1, "name": "Alice", "email": "alice@example.com", "country": "NL",
        "phone": "+31 20 555 0101",
        "orders": [
            {
                "created": "2024-01-15", "status": "shipped",
                "items": [
                    {"name": "Headphones", "quantity": 1, "price": 79.00, "discount": 10.00},
                    {"name": "Cable",      "quantity": 2, "price":  9.50, "discount": None},
                ],
                "shipments": [{"carrier": "DHL", "cost": 5.00}],
            },
            {
                "created": "2024-02-20", "status": "pending",
                "items": [
                    {"name": "Keyboard", "quantity": 1, "price": 129.00, "discount": None},
                ],
                "shipments": [{"carrier": "DHL", "cost": 5.00}],
            },
        ],
    },
    {
        "id": 2, "name": "Bob", "email": "bob@example.com", "country": "DE",
        "phone": None,
        "orders": [
            {
                "created": "2024-01-28", "status": "shipped",
                "items": [
                    {"name": "Monitor", "quantity": 1, "price": 349.00, "discount": 25.00},
                    {"name": "Stand",   "quantity": 1, "price":  49.00, "discount": None},
                ],
                "shipments": [{"carrier": "FedEx", "cost": 12.00}],
            },
        ],
    },
    {
        "id": 3, "name": "Carol", "email": "carol@example.com", "country": "NL",
        "phone": None,
        "orders": [
            {
                "created": "2024-03-05", "status": "delivered",
                "items": [
                    {"name": "Headphones", "quantity": 2, "price": 79.00, "discount": None},
                ],
                "shipments": [
                    {"carrier": "DHL", "cost": 5.00},
                    {"carrier": "DHL", "cost": 3.00},
                ],
            },
        ],
    },
]
# fmt: on


def make_catalog():
    catalog = SchemaCatalog()

    # ── customers (with nested orders → items + shipments) ──────────
    items_align = Alignment(CatalogEntry("customers.orders.items"))
    item_type = NqlType(
        ListType(
            items_align,
            NqlType(
                StructType(
                    fields=(
                        FieldDef("name", NqlType(TEXT, optional=False)),
                        FieldDef("quantity", NqlType(INT, optional=False)),
                        FieldDef("price", NqlType(FLOAT, optional=False)),
                        FieldDef("discount", NqlType(FLOAT, optional=True)),
                    )
                ),
                optional=False,
            ),
        ),
        optional=False,
    )
    shipments_align = Alignment(CatalogEntry("customers.orders.shipments"))
    shipment_type = NqlType(
        ListType(
            shipments_align,
            NqlType(
                StructType(
                    fields=(
                        FieldDef("carrier", NqlType(TEXT, optional=False)),
                        FieldDef("cost", NqlType(FLOAT, optional=False)),
                    )
                ),
                optional=False,
            ),
        ),
        optional=False,
    )
    orders_align = Alignment(CatalogEntry("customers.orders"))
    order_type = NqlType(
        ListType(
            orders_align,
            NqlType(
                StructType(
                    fields=(
                        FieldDef("created", NqlType(TEXT, optional=False)),
                        FieldDef("status", NqlType(TEXT, optional=False)),
                        FieldDef("items", item_type),
                        FieldDef("shipments", shipment_type),
                    )
                ),
                optional=False,
            ),
        ),
        optional=False,
    )
    customers_align = Alignment(CatalogEntry("customers"))
    catalog.register(
        "customers",
        NqlType(
            ListType(
                customers_align,
                NqlType(
                    StructType(
                        fields=(
                            FieldDef("id", NqlType(INT, optional=False)),
                            FieldDef("name", NqlType(TEXT, optional=False)),
                            FieldDef("email", NqlType(TEXT, optional=False)),
                            FieldDef("country", NqlType(TEXT, optional=False)),
                            FieldDef("phone", NqlType(TEXT, optional=True)),
                            FieldDef("orders", order_type),
                        )
                    ),
                    optional=False,
                ),
            ),
            optional=False,
        ),
        CUSTOMERS,
    )
    return catalog
