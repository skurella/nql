"""Values at the same cardinality have the same shape: the same number of
elements at each axis, under each row of the axes before it
(docs/cardinality.md)."""

import pytest

from nql.catalog import SchemaCatalog
from nql.exec.executor import Executor
from nql.planner import lqp
from nql.planner.annotator import Annotator
from nql.planner.lqp_builder import Builder
from nql.planner.lqp_format import format_lqp
from nql.planner.parser import Parser
from nql.types import Cardinality
from nql.values import Value
from tests.queries import ALL_QUERIES

# The list lengths of a value's cardinality axes: a nested list with one
# entry per row, `None` past the last axis.
type Shape = list[Shape] | None


def _shape(value: Value, depth: int) -> Shape:
    if depth == 0:
        return None
    assert isinstance(value, list)
    return [_shape(row, depth - 1) for row in value]


def _nodes(root: lqp.LQPNode) -> list[lqp.LQPNode]:
    """Every node of the plan once, in the order the text plan numbers them."""
    seen: dict[int, lqp.LQPNode] = {}

    def walk(node: lqp.LQPNode) -> None:
        if id(node) in seen:
            return
        for slot in lqp.slots(node):
            walk(slot.child)
        seen[id(node)] = node

    walk(root)
    return list(seen.values())


@pytest.mark.parametrize("source", ALL_QUERIES)
def test_equal_cardinality_has_equal_shape(source: str, catalog: SchemaCatalog) -> None:
    node = Parser().parse(source)
    annotator = Annotator(catalog)
    annotator.annotate(node)
    root = Builder(annotator).build(node)
    # The executor memoizes each node's value, so reading every node after
    # the root evaluates nothing twice.
    executor = Executor(catalog)
    executor.execute(root)
    nodes = _nodes(root)
    first_at: dict[Cardinality, tuple[int, Shape]] = {}
    for index, plan_node in enumerate(nodes):
        cardinality = plan_node.output_type.cardinality
        shape = _shape(executor.execute(plan_node), len(cardinality))
        first_index, first_shape = first_at.setdefault(cardinality, (index, shape))
        assert shape == first_shape, (
            f"%{first_index} and %{index} are at the same cardinality but differ in shape:"
            f" {first_shape} and {shape}\n{format_lqp(root)}"
        )
