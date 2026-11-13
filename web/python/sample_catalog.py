"""The sample catalog the playground and scripts/check-examples.mjs run
queries against. stage-assets stages it next to the nql package."""

from nql.catalog import SchemaCatalog
from nql.types import Alignment, FieldDef, FloatType, IntType, StructType, TextType


def make_catalog():
    catalog = SchemaCatalog()

    # ── customers (with nested orders → items + shipments) ──────────
    items_align = Alignment()
    item_type = StructType(
        fields=(
            FieldDef("name", TextType()),
            FieldDef("quantity", IntType()),
            FieldDef("price", FloatType()),
        ),
        cardinality=(items_align,),
    )
    shipments_align = Alignment()
    shipment_type = StructType(
        fields=(
            FieldDef("carrier", TextType()),
            FieldDef("cost", FloatType()),
        ),
        cardinality=(shipments_align,),
    )
    orders_align = Alignment()
    order_type = StructType(
        fields=(
            FieldDef("created", TextType()),
            FieldDef("status", TextType()),
            FieldDef("items", item_type),
            FieldDef("shipments", shipment_type),
        ),
        cardinality=(orders_align,),
    )
    customers_align = Alignment()
    catalog.register(
        "customers",
        StructType(
            fields=(
                FieldDef("id", IntType()),
                FieldDef("name", TextType()),
                FieldDef("email", TextType()),
                FieldDef("country", TextType()),
                FieldDef("orders", order_type),
            ),
            cardinality=(customers_align,),
        ),
        [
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
        ],
    )
    return catalog
