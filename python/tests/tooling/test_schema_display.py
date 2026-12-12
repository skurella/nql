from typing import Any

from nql.catalog import SchemaCatalog
from nql.tooling.schema_display import describe_schema
from nql.types.cardinality import Axis
from nql.types.default_catalog import FLOAT, INT, TEXT
from nql.types.element import FieldDef, StructType
from nql.types.type import NqlType, wrap
from tests.catalogs import table_alignment


def test_describe_marks_each_list_level_in_registration_order(snapshot: Any) -> None:
    catalog = SchemaCatalog()
    catalog.register("department", NqlType(TEXT, optional=False), "Engineering")
    lines = wrap(
        (Axis(table_alignment(), optional=False),),
        NqlType(
            StructType(fields=(FieldDef("price", NqlType(FLOAT, optional=False)),)), optional=False
        ),
    )
    address = NqlType(
        StructType(fields=(FieldDef("city", NqlType(TEXT, optional=False)),)), optional=False
    )
    catalog.register(
        "orders",
        wrap(
            (Axis(table_alignment(), optional=False),),
            NqlType(
                StructType(
                    fields=(
                        FieldDef("id", NqlType(INT, optional=False)),
                        FieldDef("address", address),
                        FieldDef("lines", lines),
                        FieldDef(
                            "tags",
                            wrap(
                                (Axis(table_alignment(), optional=False),),
                                NqlType(TEXT, optional=False),
                            ),
                        ),
                        FieldDef(
                            "grid",
                            wrap(
                                (
                                    Axis(table_alignment(), optional=False),
                                    Axis(table_alignment(), optional=False),
                                ),
                                NqlType(INT, optional=False),
                            ),
                        ),
                    )
                ),
                optional=False,
            ),
        ),
        [],
    )

    assert describe_schema(catalog) == snapshot


def test_describe_marks_optional_values(optional_catalog: SchemaCatalog, snapshot: Any) -> None:
    assert describe_schema(optional_catalog) == snapshot
