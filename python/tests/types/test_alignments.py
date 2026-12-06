from nql.types.alignments import alignments_of
from nql.types.cardinality import Axis
from nql.types.default_catalog import INT
from nql.types.element import FieldDef, StructType
from nql.types.type import NqlType
from tests.catalogs import table_alignment


def test_alignments_of_reads_axes_then_struct_fields() -> None:
    outer = Axis(table_alignment(), optional=False)
    inner = Axis(table_alignment(), optional=True)
    rows = NqlType(
        StructType(fields=(FieldDef("xs", NqlType(INT, (inner,), optional=False)),)),
        (outer,),
        optional=False,
    )
    assert alignments_of(rows) == [outer.alignment, inner.alignment]
