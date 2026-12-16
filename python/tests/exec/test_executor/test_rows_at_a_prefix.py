"""Projection, lift and filter nodes evaluated at fewer axes than their input:
the rows of a step whose elements are themselves lists."""

from nql.catalog import SchemaCatalog
from nql.exec.executor import Executor
from nql.planner import lqp
from nql.types.cardinality import Alignment, Axis, Cardinality, Minted
from nql.types.default_catalog import INT
from nql.types.element import BOOL, FieldDef, StructType
from nql.types.type import NqlType, wrap
from nql.values import Value


def fresh() -> Axis:
    """An axis with a fresh alignment, minted as a filter's rows."""
    return Axis(Alignment(Minted.ROWS), optional=False)


a = fresh()
b = fresh()
ROW = StructType(fields=(FieldDef("x", NqlType(INT, optional=False)),))
ROWS: Value = [[{"x": 1}, {"x": 2}], [], [{"x": 3}]]
KEEPS: Value = [True, False, False]


def rows_type(cardinality: Cardinality) -> NqlType:
    return wrap(NqlType(ROW, optional=False), cardinality)


def bools_type(cardinality: Cardinality) -> NqlType:
    return wrap(NqlType(BOOL, optional=False), cardinality)


def _executor() -> tuple[Executor, lqp.ScanNode, lqp.ScanNode]:
    catalog = SchemaCatalog()
    catalog.register("rows", rows_type((a, b)), ROWS)
    catalog.register("keeps", bools_type((a,)), KEEPS)
    rows = lqp.ScanNode(output_type=rows_type((a, b)), key="rows")
    keeps = lqp.ScanNode(output_type=bools_type((a,)), key="keeps")
    return Executor(catalog), rows, keeps


def seven() -> lqp.LiteralNode:
    return lqp.LiteralNode(output_type=NqlType(INT, optional=False), value=7)


def per_list(input_lqp: lqp.LQPNode, cardinality: Cardinality) -> lqp.ProjectionNode:
    """`7` lifted to the first axes of `input_lqp`, `cardinality`, and
    projected over them: one `7` per list at the next axis."""
    output_type = wrap(NqlType(INT, optional=False), cardinality)
    lift = lqp.LiftNode(
        output_type=output_type,
        producer=seven(),
        donor=input_lqp,
        zip_depth=0,
        depth=len(cardinality),
    )
    return lqp.ProjectionNode(
        output_type=output_type,
        input=input_lqp,
        value=lift,
        depth=len(cardinality),
        skips_null=False,
    )


def test_projection_and_lift_give_one_value_per_list() -> None:
    executor, rows, _ = _executor()
    assert executor.execute(per_list(rows, (a,))) == [7, 7, 7]


def test_filter_keeps_or_drops_whole_lists() -> None:
    executor, rows, keeps = _executor()
    kept = lqp.FilterNode(output_type=rows_type((fresh(), b)), input=rows, predicate=keeps)
    assert executor.execute(kept) == [[{"x": 1}, {"x": 2}]]


def test_filter_at_a_middle_axis_and_projection_over_three_axes() -> None:
    # `deep @ (a, b, c)`: the predicate at `(a, b)` keeps or drops the lists
    # at axis `c`, an empty one included; a projection and a lift at
    # `(a, b)` give one value per such list.
    c = fresh()
    catalog = SchemaCatalog()
    catalog.register("deep", rows_type((a, b, c)), [[[{"x": 1}], []], [], [[{"x": 2}, {"x": 3}]]])
    catalog.register("keeps", bools_type((a, b)), [[False, True], [], [True]])
    deep = lqp.ScanNode(output_type=rows_type((a, b, c)), key="deep")
    keeps = lqp.ScanNode(output_type=bools_type((a, b)), key="keeps")
    kept = lqp.FilterNode(output_type=rows_type((a, fresh(), c)), input=deep, predicate=keeps)
    executor = Executor(catalog)
    assert executor.execute(kept) == [[[]], [], [[{"x": 2}, {"x": 3}]]]
    assert executor.execute(per_list(deep, (a, b))) == [[7, 7], [], [7]]
