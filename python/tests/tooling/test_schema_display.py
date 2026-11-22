from nql.catalog import SchemaCatalog
from nql.tooling.schema_display import describe_schema
from nql.types import FieldDef, FloatType, IntType, NqlType, StructType, TextType
from nql.types.cardinality import Alignment, Axis


def test_describe_marks_each_list_level_in_registration_order() -> None:
    catalog = SchemaCatalog()
    catalog.register("department", NqlType(TextType()), "Engineering")
    lines = NqlType(
        StructType(fields=(FieldDef("price", NqlType(FloatType())),)),
        cardinality=(Axis(Alignment()),),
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
                    FieldDef("tags", NqlType(TextType(), cardinality=(Axis(Alignment()),))),
                    FieldDef(
                        "grid",
                        NqlType(IntType(), cardinality=(Axis(Alignment()), Axis(Alignment()))),
                    ),
                )
            ),
            cardinality=(Axis(Alignment()),),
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


def test_describe_exports_optional_levels_only_where_one_is_optional() -> None:
    catalog = SchemaCatalog()
    catalog.register("mark", NqlType(IntType(), optional=True), None)
    catalog.register(
        "marks", NqlType(IntType(), (Axis(Alignment(), optional=True),), optional=True), None
    )
    catalog.register("count", NqlType(IntType()), 0)

    assert describe_schema(catalog) == [
        {"name": "mark", "type": "int", "alignments": [], "optional": True},
        {
            "name": "marks",
            "type": "int",
            "alignments": ["A"],
            "optional": True,
            "optional_alignments": [True],
        },
        {"name": "count", "type": "int", "alignments": []},
    ]
