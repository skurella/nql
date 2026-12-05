"""`skipping_null` builds a step on an optional value between an
`AssumePresentNode` and a `RestoreNullNode`, and a step on a present one
directly."""

from nql.functions.builtins import UNARY_OPS
from nql.planner import lqp
from nql.planner.lqp.optional import skipping_null
from nql.types import IntType, NqlType
from nql.types.cardinality import Axis
from tests.catalogs import table_alignment

a = table_alignment()


def _ints(*axes: Axis, optional: bool) -> lqp.ScanNode:
    return lqp.ScanNode(output_type=NqlType(IntType(), axes, optional=optional), key="ints")


def _negate(input_lqp: lqp.LQPNode) -> lqp.LQPNode:
    """A step that keeps its input's type: unary minus."""
    return lqp.UnaryExprNode(
        output_type=input_lqp.output_type,
        op=UNARY_OPS["-"],
        operand=input_lqp,
    )


def test_a_present_value_is_built_on_as_it_is() -> None:
    ints = _ints(Axis(a, optional=False), optional=True)
    built: list[lqp.LQPNode] = []

    def build(input_lqp: lqp.LQPNode) -> lqp.LQPNode:
        built.append(input_lqp)
        return _negate(input_lqp)

    # The list is not optional; its optional elements are bound as they are.
    result = skipping_null(ints, 0, build)
    assert built == [ints]
    assert isinstance(result, lqp.UnaryExprNode)


def test_an_optional_list_is_built_on_present_and_restored() -> None:
    ints = _ints(Axis(a, optional=True), optional=False)
    built: list[lqp.LQPNode] = []

    def build(input_lqp: lqp.LQPNode) -> lqp.LQPNode:
        built.append(input_lqp)
        return _negate(input_lqp)

    result = skipping_null(ints, 0, build)
    [present] = built
    assert isinstance(present, lqp.AssumePresentNode)
    assert present.input is ints
    assert present.depth == 0
    assert present.output_type == NqlType(IntType(), (Axis(a, optional=False),), optional=False)
    assert isinstance(result, lqp.RestoreNullNode)
    assert result.mask is ints
    assert result.depth == 0
    assert result.output_type == NqlType(IntType(), (Axis(a, optional=True),), optional=False)


def test_an_optional_value_per_row_is_built_on_present_and_restored() -> None:
    ints = _ints(Axis(a, optional=False), optional=True)

    # One optional value per row of `(A,)`: skipped one level in.
    result = skipping_null(ints, 1, _negate)
    assert isinstance(result, lqp.RestoreNullNode)
    assert result.depth == 1
    present = result.value
    assert isinstance(present, lqp.UnaryExprNode)
    assert isinstance(present.operand, lqp.AssumePresentNode)
    assert present.operand.output_type == NqlType(
        IntType(), (Axis(a, optional=False),), optional=False
    )
    assert result.output_type == ints.output_type
