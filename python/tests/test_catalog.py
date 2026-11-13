from nql.catalog import SchemaCatalog
from nql.types import Alignment, FieldDef, FloatType, IntType, StructType, TextType


def test_describe_marks_each_list_level_in_registration_order() -> None:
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
                FieldDef("tags", TextType(cardinality=(Alignment(),))),
                FieldDef("grid", IntType(cardinality=(Alignment(), Alignment()))),
            ),
            cardinality=(Alignment(),),
        ),
        [],
    )

    assert catalog.describe() == [
        {"name": "department", "type": "text"},
        {
            "name": "orders",
            "type": "struct[]",
            "fields": [
                {"name": "id", "type": "int"},
                {"name": "address", "type": "struct", "fields": [{"name": "city", "type": "text"}]},
                {
                    "name": "lines",
                    "type": "struct[]",
                    "fields": [{"name": "price", "type": "float"}],
                },
                {"name": "tags", "type": "text[]"},
                {"name": "grid", "type": "int[][]"},
            ],
        },
    ]
