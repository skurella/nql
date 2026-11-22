"""LQP nodes check whether their outputs may be null against their inputs."""

from collections.abc import Callable

import pytest

from nql.functions.builtins import BINARY_OPS, LIST_FUNCTIONS, UNARY_OPS
from nql.functions.declarations import AggregateFunction
from nql.planner import lqp
from nql.types import BoolType, FieldDef, IntType, NqlType, StructType
from nql.types.cardinality import Alignment, Axis

a = Alignment()
b = Alignment()


def _axis(alignment: Alignment, *, optional: bool = False) -> Axis:
    return Axis(alignment, optional=optional)


def _sum() -> AggregateFunction:
    function = LIST_FUNCTIONS["sum"]
    assert isinstance(function, AggregateFunction)
    return function


def ints(*axes: Axis, optional: bool = False) -> lqp.ScanNode:
    return lqp.ScanNode(output_type=NqlType(IntType(), axes, optional=optional), key="ints")


def bools(*axes: Axis, optional: bool = False) -> lqp.ScanNode:
    return lqp.ScanNode(output_type=NqlType(BoolType(), axes, optional=optional), key="bools")


def _row(*axes: Axis, optional: bool = False) -> NqlType:
    x = FieldDef("x", NqlType(IntType(), (), optional=False))
    return NqlType(StructType(fields=(x,)), axes, optional=optional)


def rows(*axes: Axis, optional: bool = False) -> lqp.ScanNode:
    return lqp.ScanNode(output_type=_row(*axes, optional=optional), key="rows")


def _int(*axes: Axis, optional: bool = False) -> NqlType:
    return NqlType(IntType(), axes, optional=optional)


VIOLATIONS: dict[str, tuple[Callable[[], object], str]] = {
    "unary_drops_optional": (
        lambda: lqp.UnaryExprNode(_int(), UNARY_OPS["-"], ints(optional=True)),
        "UnaryExprNode output element optional",
    ),
    "binary_drops_optional": (
        lambda: lqp.BinaryExprNode(_int(), BINARY_OPS["+"], ints(optional=True), ints()),
        "optional exactly where an operand is",
    ),
    "field_access_drops_optional": (
        lambda: lqp.FieldAccessNode(_int(), rows(optional=True), "x"),
        "effective type of field",
    ),
    "lift_drops_optional": (
        lambda: lqp.LiftNode(_int(_axis(a)), ints(optional=True), ints(_axis(a)), 0),
        "LiftNode output element optional",
    ),
    "projection_output_optional": (
        lambda: lqp.ProjectionNode(_row(optional=True), (), None),
        "ProjectionNode output struct is optional",
    ),
    "filter_drops_element_optional": (
        lambda: lqp.FilterNode(_int(_axis(b)), ints(_axis(a), optional=True), bools(_axis(a))),
        "FilterNode output element optional",
    ),
    "filter_drops_list_optional": (
        lambda: lqp.FilterNode(
            _int(_axis(b)), ints(_axis(a, optional=True)), bools(_axis(a, optional=True))
        ),
        "FilterNode output list optional",
    ),
    "filter_on_optional_predicate": (
        lambda: lqp.FilterNode(_int(_axis(b)), ints(_axis(a)), bools(_axis(a), optional=True)),
        "FilterNode predicate is optional",
    ),
    "aggregate_folds_optional_list": (
        lambda: lqp.AggregateNode(_int(), _sum(), ints(_axis(a, optional=True))),
        "folds optional values",
    ),
    "aggregate_folds_optional_elements": (
        lambda: lqp.AggregateNode(_int(), _sum(), ints(_axis(a), optional=True)),
        "folds optional values",
    ),
    "flatten_of_optional_inner_lists": (
        lambda: lqp.FlattenNode(_int(_axis(Alignment())), ints(_axis(a), _axis(b, optional=True))),
        "FlattenNode input has an optional list",
    ),
    "flatten_drops_element_optional": (
        lambda: lqp.FlattenNode(_int(_axis(Alignment())), ints(_axis(a), _axis(b), optional=True)),
        "FlattenNode output element optional",
    ),
    "flatten_output_list_optional": (
        lambda: lqp.FlattenNode(_int(_axis(Alignment(), optional=True)), ints(_axis(a), _axis(b))),
        "FlattenNode output list is optional",
    ),
    "aggregate_output_optional": (
        lambda: lqp.AggregateNode(_int(optional=True), _sum(), ints(_axis(a))),
        "AggregateNode output is optional",
    ),
    "literal_optional": (
        lambda: lqp.LiteralNode(_int(optional=True), 1),
        "LiteralNode output is optional",
    ),
}


@pytest.mark.parametrize(("build", "message"), VIOLATIONS.values(), ids=VIOLATIONS.keys())
def test_node_rejects_inconsistent_optional_flags(
    build: Callable[[], object], message: str
) -> None:
    with pytest.raises(AssertionError, match=message):
        build()
