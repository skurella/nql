from nql.catalog import SchemaCatalog
from nql.tooling.schema_display import describe_schema
from nql.types import Alignment, FieldDef, FloatType, IntType, NqlType, StructType, TextType


def test_describe_marks_each_list_level_in_registration_order() -> None:
    catalog = SchemaCatalog()
    catalog.register("department", NqlType(TextType()), "Engineering")
    lines = NqlType(
        StructType(fields=(FieldDef("price", NqlType(FloatType())),)), cardinality=(Alignment(),)
    )
    address = NqlType(StructType(fields=(FieldDef("city", NqlType(TextType())),)))
    catalog.register(
        "orders",
        NqlType(
            StructType(
                fields=(
                    FieldDef("id", NqlType(IntType())),
                    FieldDef("address", address),
                    FieldDef("lines", lines),
                    FieldDef("tags", NqlType(TextType(), cardinality=(Alignment(),))),
                    FieldDef("grid", NqlType(IntType(), cardinality=(Alignment(), Alignment()))),
                )
            ),
            cardinality=(Alignment(),),
        ),
        [],
    )

    assert describe_schema(catalog) == [
        {"name": "department", "type": "text", "alignments": []},
        {
            "name": "orders",
            "type": "struct",
            "alignments": ["A"],
            "fields": [
                {"name": "id", "type": "int", "alignments": []},
                {
                    "name": "address",
                    "type": "struct",
                    "alignments": [],
                    "fields": [{"name": "city", "type": "text", "alignments": []}],
                },
                {
                    "name": "lines",
                    "type": "struct",
                    "alignments": ["B"],
                    "fields": [{"name": "price", "type": "float", "alignments": []}],
                },
                {"name": "tags", "type": "text", "alignments": ["C"]},
                {"name": "grid", "type": "int", "alignments": ["D", "E"]},
            ],
        },
    ]


def test_describe_counts_list_levels_beyond_the_parent() -> None:
    # Field access lifts a field's type into its parent's cardinality, so a
    # field may store the parent's alignments as a prefix of its own.
    people = Alignment()
    tags = Alignment()
    visits = Alignment()
    catalog = SchemaCatalog()
    catalog.register(
        "people",
        NqlType(
            StructType(
                fields=(
                    FieldDef("tags", NqlType(TextType(), cardinality=(people, tags))),
                    FieldDef(
                        "visits",
                        NqlType(
                            StructType(fields=(FieldDef("day", NqlType(TextType())),)),
                            cardinality=(people, visits),
                        ),
                    ),
                )
            ),
            cardinality=(people,),
        ),
        [],
    )

    assert describe_schema(catalog) == [
        {
            "name": "people",
            "type": "struct",
            "alignments": ["A"],
            "fields": [
                {"name": "tags", "type": "text", "alignments": ["B"]},
                {
                    "name": "visits",
                    "type": "struct",
                    "alignments": ["C"],
                    "fields": [{"name": "day", "type": "text", "alignments": []}],
                },
            ],
        },
    ]
