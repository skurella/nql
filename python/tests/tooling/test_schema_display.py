from typing import Any

from nql.catalog import SchemaCatalog
from nql.tooling.schema_display import describe_schema
from nql.types import FieldDef, FloatType, IntType, NqlType, StructType, TextType
from nql.types.cardinality import Axis
from tests.catalogs import table_alignment


def test_describe_marks_each_list_level_in_registration_order(snapshot: Any) -> None:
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

    assert describe_schema(catalog) == snapshot


def test_describe_marks_optional_values(optional_catalog: SchemaCatalog, snapshot: Any) -> None:
    assert describe_schema(optional_catalog) == snapshot
