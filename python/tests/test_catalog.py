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


def test_describe_counts_list_levels_beyond_the_parent() -> None:
    # Field access lifts a field's type into its parent's cardinality, so a
    # field may store the parent's axes as a prefix of its own.
    people = Alignment()
    tags = Alignment()
    visits = Alignment()
    catalog = SchemaCatalog()
    catalog.register(
        "people",
        StructType(
            fields=(
                FieldDef("tags", TextType(cardinality=(people, tags))),
                FieldDef(
                    "visits",
                    StructType(fields=(FieldDef("day", TextType()),), cardinality=(people, visits)),
                ),
            ),
            cardinality=(people,),
        ),
        [],
    )

    assert catalog.describe() == [
        {
            "name": "people",
            "type": "struct[]",
            "fields": [
                {"name": "tags", "type": "text[]"},
                {"name": "visits", "type": "struct[]", "fields": [{"name": "day", "type": "text"}]},
            ],
        },
    ]
