"""The sample catalog the playground and tests/examples.test.mjs run
queries against. stage-assets stages it next to the nql package."""

from nql.catalog import SchemaCatalog
from nql.types import FieldDef, FloatType, IntType, NqlType, StructType, TextType
from nql.types.cardinality import Alignment, Axis, CatalogEntry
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
        StructType(
            fields=(
                FieldDef("name", NqlType(TextType(), optional=False)),
                FieldDef("quantity", NqlType(IntType(), optional=False)),
                FieldDef("price", NqlType(FloatType(), optional=False)),
                FieldDef("discount", NqlType(FloatType(), optional=True)),
            )
        ),
        cardinality=(Axis(items_align, optional=False),),
        optional=False,
    )
    shipments_align = Alignment(CatalogEntry("customers.orders.shipments"))
    shipment_type = NqlType(
        StructType(
            fields=(
                FieldDef("carrier", NqlType(TextType(), optional=False)),
                FieldDef("cost", NqlType(FloatType(), optional=False)),
            )
        ),
        cardinality=(Axis(shipments_align, optional=False),),
        optional=False,
    )
    orders_align = Alignment(CatalogEntry("customers.orders"))
    order_type = NqlType(
        StructType(
            fields=(
                FieldDef("created", NqlType(TextType(), optional=False)),
                FieldDef("status", NqlType(TextType(), optional=False)),
                FieldDef("items", item_type),
                FieldDef("shipments", shipment_type),
            )
        ),
        cardinality=(Axis(orders_align, optional=False),),
        optional=False,
    )
    customers_align = Alignment(CatalogEntry("customers"))
    catalog.register(
        "customers",
        NqlType(
            StructType(
                fields=(
                    FieldDef("id", NqlType(IntType(), optional=False)),
                    FieldDef("name", NqlType(TextType(), optional=False)),
                    FieldDef("email", NqlType(TextType(), optional=False)),
                    FieldDef("country", NqlType(TextType(), optional=False)),
                    FieldDef("phone", NqlType(TextType(), optional=True)),
                    FieldDef("orders", order_type),
                )
            ),
            cardinality=(Axis(customers_align, optional=False),),
            optional=False,
        ),
        CUSTOMERS,
    )
    return catalog
