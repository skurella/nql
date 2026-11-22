"""The sample catalog the playground and tests/examples.test.mjs run
queries against. stage-assets stages it next to the nql package."""

from nql.catalog import SchemaCatalog
from nql.types import FieldDef, FloatType, IntType, NqlType, StructType, TextType
from nql.types.cardinality import Alignment, Axis
from nql.values import Value

# The rows, hand-aligned for reading; ruff leaves them as written.
# fmt: off
CUSTOMERS: Value = [
    {
        "id": 1, "name": "Alice", "email": "alice@example.com", "country": "NL",
        "orders": [
            {
                "created": "2024-01-15", "status": "shipped",
                "items": [
                    {"name": "Headphones", "quantity": 1, "price": 79.00},
                    {"name": "Cable",      "quantity": 2, "price":  9.50},
                ],
                "shipments": [{"carrier": "DHL", "cost": 5.00}],
            },
            {
                "created": "2024-02-20", "status": "pending",
                "items": [
                    {"name": "Keyboard", "quantity": 1, "price": 129.00},
                ],
                "shipments": [{"carrier": "DHL", "cost": 5.00}],
            },
        ],
    },
    {
        "id": 2, "name": "Bob", "email": "bob@example.com", "country": "DE",
        "orders": [
            {
                "created": "2024-01-28", "status": "shipped",
                "items": [
                    {"name": "Monitor", "quantity": 1, "price": 349.00},
                    {"name": "Stand",   "quantity": 1, "price":  49.00},
                ],
                "shipments": [{"carrier": "FedEx", "cost": 12.00}],
            },
        ],
    },
    {
        "id": 3, "name": "Carol", "email": "carol@example.com", "country": "NL",
        "orders": [
            {
                "created": "2024-03-05", "status": "delivered",
                "items": [
                    {"name": "Headphones", "quantity": 2, "price": 79.00},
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
    items_align = Alignment()
    item_type = NqlType(
        StructType(
            fields=(
                FieldDef("name", NqlType(TextType())),
                FieldDef("quantity", NqlType(IntType())),
                FieldDef("price", NqlType(FloatType())),
            )
        ),
        cardinality=(Axis(items_align),),
    )
    shipments_align = Alignment()
    shipment_type = NqlType(
        StructType(
            fields=(
                FieldDef("carrier", NqlType(TextType())),
                FieldDef("cost", NqlType(FloatType())),
            )
        ),
        cardinality=(Axis(shipments_align),),
    )
    orders_align = Alignment()
    order_type = NqlType(
        StructType(
            fields=(
                FieldDef("created", NqlType(TextType())),
                FieldDef("status", NqlType(TextType())),
                FieldDef("items", item_type),
                FieldDef("shipments", shipment_type),
            )
        ),
        cardinality=(Axis(orders_align),),
    )
    customers_align = Alignment()
    catalog.register(
        "customers",
        NqlType(
            StructType(
                fields=(
                    FieldDef("id", NqlType(IntType())),
                    FieldDef("name", NqlType(TextType())),
                    FieldDef("email", NqlType(TextType())),
                    FieldDef("country", NqlType(TextType())),
                    FieldDef("orders", order_type),
                )
            ),
            cardinality=(Axis(customers_align),),
        ),
        CUSTOMERS,
    )
    return catalog
