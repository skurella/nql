"""Projection and filter nodes evaluated at fewer axes than their input:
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


def empty_struct(cardinality: Cardinality) -> NqlType:
    return wrap(NqlType(StructType(fields=()), optional=False), cardinality)


def _executor() -> tuple[Executor, lqp.ScanNode, lqp.ScanNode]:
    catalog = SchemaCatalog()
    catalog.register("rows", rows_type((a, b)), ROWS)
    catalog.register("keeps", bools_type((a,)), KEEPS)
    rows = lqp.ScanNode(output_type=rows_type((a, b)), key="rows")
    keeps = lqp.ScanNode(output_type=bools_type((a,)), key="keeps")
    return Executor(catalog), rows, keeps


def empty_struct_node() -> lqp.StructNode:
    return lqp.StructNode(output_type=empty_struct(()), fields=())


def test_projection_of_the_empty_struct_gives_one_struct_per_list() -> None:
    executor, rows, _ = _executor()
    per_list = lqp.ProjectionNode(
        output_type=empty_struct((a,)), input=rows, value=empty_struct_node()
    )
    assert executor.execute(per_list) == [{}, {}, {}]


def test_filter_keeps_or_drops_whole_lists() -> None:
    executor, rows, keeps = _executor()
    kept = lqp.FilterNode(output_type=rows_type((fresh(), b)), input=rows, predicate=keeps)
    assert executor.execute(kept) == [[{"x": 1}, {"x": 2}]]


def test_filter_at_a_middle_axis_and_projection_over_three_axes() -> None:
    # `deep @ (a, b, c)`: the predicate at `(a, b)` keeps or drops the lists
    # at axis `c`, an empty one included; a projection of the struct `{}`
    # at `(a, b)` gives one struct per such list.
    c = fresh()
    catalog = SchemaCatalog()
    catalog.register("deep", rows_type((a, b, c)), [[[{"x": 1}], []], [], [[{"x": 2}, {"x": 3}]]])
    catalog.register("keeps", bools_type((a, b)), [[False, True], [], [True]])
    deep = lqp.ScanNode(output_type=rows_type((a, b, c)), key="deep")
    keeps = lqp.ScanNode(output_type=bools_type((a, b)), key="keeps")
    kept = lqp.FilterNode(output_type=rows_type((a, fresh(), c)), input=deep, predicate=keeps)
    per_list = lqp.ProjectionNode(
        output_type=empty_struct((a, b)), input=deep, value=empty_struct_node()
    )
    executor = Executor(catalog)
    assert executor.execute(kept) == [[[]], [], [[{"x": 2}, {"x": 3}]]]
    assert executor.execute(per_list) == [[{}, {}], [], [{}]]
