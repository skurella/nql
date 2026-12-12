from nql.catalog import SchemaCatalog
from nql.exec.executor import Executor
from nql.planner import lqp
from nql.types.cardinality import Alignment, Axis, Minted
from nql.types.default_catalog import INT
from nql.types.type import NqlType, wrap
from tests.catalogs import table_alignment


def test_list_literal_gives_null_for_a_null_list_in_its_context() -> None:
    # `[it, it]` per element of each inner list of `xss: list(list(int)?)`,
    # with `K` at both axes: a null inner list gives null, an empty one an
    # empty list, and each element a list of two. No query reaches this
    # today: steps on a list of optional lists are not supported yet.
    cardinality = (Axis(table_alignment(), optional=False), Axis(table_alignment(), optional=True))
    catalog = SchemaCatalog()
    catalog.register("xss", wrap(cardinality, NqlType(INT, optional=False)), [[1, 2], None, []])
    xss = lqp.ScanNode(output_type=wrap(cardinality, NqlType(INT, optional=False)), key="xss")
    pairs = lqp.ListLiteralNode(
        output_type=wrap(
            (*cardinality, Axis(Alignment(Minted.LITERAL), optional=False)),
            NqlType(INT, optional=False),
        ),
        elements=(xss, xss),
        depth=2,
    )
    assert Executor(catalog).execute(pairs) == [[[1, 1], [2, 2]], None, []]
