"""`FlattenNode` joins the axes its output type says, past the enclosing
context `K`, and keeps the axes after them."""

import pytest

from nql.catalog import SchemaCatalog
from nql.planner import lqp
from nql.types.cardinality import Alignment, Axis, Minted
from nql.types.default_catalog import INT
from nql.types.type import NqlType, wrap
from nql.values import ErrorValue, Value
from tests.catalogs import table_alignment
from tests.exec.test_executor.raw_executor import RawExecutor

# Lists of different lengths, an empty and a null one at each level below
# the first, and a null element.
NESTED: Value = [[[[1, None], []], [], [[2], None]], [], None, [None, [[3, 4, 5]]]]

ERROR = ErrorValue("division by zero")


def flatten_node(axes: tuple[Axis, ...], context_depth: int, joined_depth: int) -> lqp.FlattenNode:
    """A flatten of `nested`, a list of optional ints at `axes`."""
    element = NqlType(INT, optional=True)
    joined_axis = Axis(Alignment(Minted.ROWS), optional=axes[context_depth].optional)
    kept_axes = axes[context_depth + joined_depth :]
    return lqp.FlattenNode(
        output_type=wrap(element, (*axes[:context_depth], joined_axis, *kept_axes)),
        input=lqp.ScanNode(output_type=wrap(element, axes), key="nested"),
    )


def flattened(node: lqp.FlattenNode, nested: Value) -> Value:
    """What `node` gives where its input's value is `nested`."""
    catalog = SchemaCatalog()
    catalog.register("nested", node.input.output_type, nested)
    return RawExecutor(catalog).raw_value(node)


@pytest.mark.parametrize(
    ("context_depth", "joined_depth", "expected"),
    [
        (0, 2, [[[1, None], []], [], [[2], None], None, [[3, 4, 5]]]),
        (0, 3, [[1, None], [], [2], None, [3, 4, 5]]),
        (0, 4, [1, None, 2, 3, 4, 5]),
        (1, 2, [[[1, None], [], [2], None], [], None, [[3, 4, 5]]]),
        (1, 3, [[1, None, 2], [], None, [3, 4, 5]]),
        (2, 2, [[[1, None], [], [2]], [], None, [None, [3, 4, 5]]]),
    ],
)
def test_flatten_joins_the_given_axes(
    context_depth: int, joined_depth: int, expected: Value
) -> None:
    axes = tuple(Axis(table_alignment(), optional=depth > 0) for depth in range(4))
    node = flatten_node(axes, context_depth, joined_depth)
    assert node.context_depth == context_depth
    assert node.joined_depth == joined_depth
    assert flattened(node, NESTED) == expected


def test_flatten_in_a_context_that_repeats_an_alignment() -> None:
    a, b, c = (Axis(table_alignment(), optional=False) for _ in range(3))
    node = flatten_node((a, a, b, c), 2, 2)
    assert node.context_depth == 2
    assert node.joined_depth == 2
    nested: Value = [[[[1], [2, 3]], []], [[[]], [[4]]]]
    assert flattened(node, nested) == [[[1, 2, 3], []], [[], [4]]]


@pytest.mark.parametrize(
    ("nested", "expected"),
    [
        # In place of a list that is joined: the whole result is the error.
        ([[[1], [2, 3]], ERROR], ERROR),
        # In place of a list that is kept, or inside it: the error stays there.
        ([[[1], ERROR], [[2, ERROR]]], [[1], ERROR, [2, ERROR]]),
    ],
)
def test_flatten_of_error_values(nested: Value, expected: Value) -> None:
    axes = tuple(Axis(table_alignment(), optional=False) for _ in range(3))
    assert flattened(flatten_node(axes, 0, 2), nested) == expected
