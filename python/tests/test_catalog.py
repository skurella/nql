from nql.catalog import SchemaCatalog
from nql.types import Alignment, FieldDef, FloatType, IntType, StructType, TextType


def test_describe_nests_tables_and_structs_in_registration_order() -> None:
    catalog = SchemaCatalog()
    catalog.register("department", TextType(), "Engineering")
    lines = StructType(
        fields=(FieldDef("price", FloatType()),),
        cardinality=(Alignment(),),
    )
    address = StructType(fields=(FieldDef("city", TextType()),))
    catalog.register(
        "orders",
        StructType(
            fields=(
                FieldDef("id", IntType()),
                FieldDef("address", address),
                FieldDef("lines", lines),
            ),
            cardinality=(Alignment(),),
        ),
        [],
    )

    assert catalog.describe() == [
        {"name": "department", "type": "text"},
        {
            "name": "orders",
            "type": "table",
            "fields": [
                {"name": "id", "type": "int"},
                {"name": "address", "type": "struct", "fields": [{"name": "city", "type": "text"}]},
                {"name": "lines", "type": "table", "fields": [{"name": "price", "type": "float"}]},
            ],
        },
    ]
