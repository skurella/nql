from nql.catalog import SchemaCatalog
from nql.exec.executor import Executor
from nql.planner import lqp
from nql.types.cardinality import Axis
from nql.types.default_catalog import INT
from nql.types.type import NqlType, wrap
from tests.catalogs import table_alignment


def test_lift_follows_zip_depth_when_an_alignment_repeats() -> None:
    # `(S)` lifted to `(S, S)` either pairs with nothing (each row gets the
    # whole column) or pairs with the first position (each row gets its own
    # value, repeated); cardinalities alone cannot tell the two apart.
    s = table_alignment()
    catalog = SchemaCatalog()
    catalog.register("xs", wrap(NqlType(INT, optional=False), (Axis(s, optional=False),)), [1, 2])
    xs = lqp.ScanNode(
        output_type=wrap(NqlType(INT, optional=False), (Axis(s, optional=False),)),
        key="xs",
    )
    whole_column = lqp.LiftNode(
        output_type=wrap(
            NqlType(INT, optional=False), (Axis(s, optional=False), Axis(s, optional=False))
        ),
        producer=xs,
        donor=xs,
        zip_depth=0,
        depth=1,
    )
    own_value = lqp.LiftNode(
        output_type=wrap(
            NqlType(INT, optional=False), (Axis(s, optional=False), Axis(s, optional=False))
        ),
        producer=xs,
        donor=whole_column,
        zip_depth=1,
        depth=2,
    )
    executor = Executor(catalog)
    assert executor.execute(whole_column) == [[1, 2], [1, 2]]
    assert executor.execute(own_value) == [[1, 1], [2, 2]]
