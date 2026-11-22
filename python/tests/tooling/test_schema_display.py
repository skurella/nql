from nql.catalog import SchemaCatalog
from nql.tooling.schema_display import describe_schema
from nql.types import FieldDef, FloatType, IntType, NqlType, StructType, TextType
from nql.types.cardinality import Axis
from tests.catalog import table_alignment


def test_describe_marks_each_list_level_in_registration_order() -> None:
    catalog = SchemaCatalog()
    catalog.register("department", NqlType(TextType(), optional=False), "Engineering")
    lines = NqlType(
        StructType(fields=(FieldDef("price", NqlType(FloatType(), optional=False)),)),
        cardinality=(Axis(table_alignment(), optional=False),),
        optional=False,
    )
    address = NqlType(
        StructType(fields=(FieldDef("city", NqlType(TextType(), optional=False)),)), optional=False
    )
    catalog.register(
        "orders",
        NqlType(
            StructType(
                fields=(
                    FieldDef("id", NqlType(IntType(), optional=False)),
                    FieldDef("address", address),
                    FieldDef("lines", lines),
                    FieldDef(
                        "tags",
                        NqlType(
                            TextType(),
                            cardinality=(Axis(table_alignment(), optional=False),),
                            optional=False,
                        ),
                    ),
                    FieldDef(
                        "grid",
                        NqlType(
                            IntType(),
                            cardinality=(
                                Axis(table_alignment(), optional=False),
                                Axis(table_alignment(), optional=False),
                            ),
                            optional=False,
                        ),
                    ),
                )
            ),
            cardinality=(Axis(table_alignment(), optional=False),),
            optional=False,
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
