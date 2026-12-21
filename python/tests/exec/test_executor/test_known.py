"""`Executor(known=...)` starts with values for some nodes, which are not executed."""

from nql.catalog import SchemaCatalog
from nql.exec.executor import Executor
from nql.planner import lqp
from nql.types.cardinality import Axis
from nql.types.default_catalog import FLOAT, INT, TYPE_CATALOG
from nql.types.type import NqlType, cardinality_of, wrap
from tests.catalogs import table_alignment


def _scan(key: str) -> lqp.ScanNode:
    return lqp.ScanNode(
        output_type=wrap(NqlType(INT, optional=False), (Axis(table_alignment(), optional=False),)),
        key=key,
    )


def test_a_known_node_is_not_executed() -> None:
    # `xs` is not in the catalog, so executing it would fail.
    xs = _scan("xs")
    assert Executor(SchemaCatalog(), known={xs: [1, 2]}).execute(xs) == [1, 2]


def test_a_known_value_is_what_the_node_gives_to_its_parents() -> None:
    xs = _scan("xs")
    conversion = TYPE_CATALOG.conversion(INT, FLOAT)
    assert conversion is not None
    cast = lqp.CastNode(
        output_type=wrap(NqlType(FLOAT, optional=False), cardinality_of(xs.output_type)),
        operand=xs,
        conversion=conversion,
        cast_if=False,
        depth=1,
    )
    assert Executor(SchemaCatalog(), known={xs: [1, 2]}).execute(cast) == [1.0, 2.0]
