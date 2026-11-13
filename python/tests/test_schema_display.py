from nql.catalog import SchemaCatalog
from nql.tooling.schema_display import describe_schema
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

    assert describe_schema(catalog) == [
        {"name": "department", "type": "text", "axes": []},
        {
            "name": "orders",
            "type": "struct",
            "axes": ["A"],
            "fields": [
                {"name": "id", "type": "int", "axes": []},
                {
                    "name": "address",
                    "type": "struct",
                    "axes": [],
                    "fields": [{"name": "city", "type": "text", "axes": []}],
                },
                {
                    "name": "lines",
                    "type": "struct",
                    "axes": ["B"],
                    "fields": [{"name": "price", "type": "float", "axes": []}],
                },
                {"name": "tags", "type": "text", "axes": ["C"]},
                {"name": "grid", "type": "int", "axes": ["D", "E"]},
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

    assert describe_schema(catalog) == [
        {
            "name": "people",
            "type": "struct",
            "axes": ["A"],
            "fields": [
                {"name": "tags", "type": "text", "axes": ["B"]},
                {
                    "name": "visits",
                    "type": "struct",
                    "axes": ["C"],
                    "fields": [{"name": "day", "type": "text", "axes": []}],
                },
            ],
        },
    ]
