"""LQP nodes check whether their outputs may be null against their inputs."""

from collections.abc import Callable
from typing import Any

import pytest

from nql.functions.builtins import BINARY_OPS, LIST_FUNCTIONS, UNARY_OPS
from nql.functions.declarations import AggregateFunction
from nql.planner import lqp
from nql.types import BoolType, FieldDef, IntType, NqlType, StructType
from nql.types.cardinality import Alignment, Axis, Minted
from tests.catalog import table_alignment

a = table_alignment()
b = table_alignment()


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


VIOLATIONS: dict[str, Callable[[], object]] = {
    "unary_drops_optional": lambda: lqp.UnaryExprNode(_int(), UNARY_OPS["-"], ints(optional=True)),
    "binary_drops_optional": lambda: lqp.BinaryExprNode(
        _int(), BINARY_OPS["+"], ints(optional=True), ints()
    ),
    "field_access_drops_optional": lambda: lqp.FieldAccessNode(_int(), rows(optional=True), "x"),
    "lift_drops_optional": lambda: lqp.LiftNode(
        _int(_axis(a)), ints(optional=True), ints(_axis(a)), 0
    ),
    "projection_output_optional": lambda: lqp.ProjectionNode(_row(optional=True), (), None),
    "filter_drops_element_optional": lambda: lqp.FilterNode(
        _int(_axis(b)), ints(_axis(a), optional=True), bools(_axis(a))
    ),
    "filter_drops_list_optional": lambda: lqp.FilterNode(
        _int(_axis(b)), ints(_axis(a, optional=True)), bools(_axis(a, optional=True))
    ),
    "filter_on_optional_predicate": lambda: lqp.FilterNode(
        _int(_axis(b)), ints(_axis(a)), bools(_axis(a), optional=True)
    ),
    "aggregate_folds_optional_list": lambda: lqp.AggregateNode(
        _int(), _sum(), ints(_axis(a, optional=True))
    ),
    "aggregate_folds_optional_elements": lambda: lqp.AggregateNode(
        _int(), _sum(), ints(_axis(a), optional=True)
    ),
    "flatten_of_optional_inner_lists": lambda: lqp.FlattenNode(
        _int(_axis(Alignment(Minted.ROWS))), ints(_axis(a), _axis(b, optional=True))
    ),
    "flatten_drops_element_optional": lambda: lqp.FlattenNode(
        _int(_axis(Alignment(Minted.ROWS))), ints(_axis(a), _axis(b), optional=True)
    ),
    "flatten_output_list_optional": lambda: lqp.FlattenNode(
        _int(_axis(Alignment(Minted.ROWS), optional=True)), ints(_axis(a), _axis(b))
    ),
    "aggregate_output_optional": lambda: lqp.AggregateNode(
        _int(optional=True), _sum(), ints(_axis(a))
    ),
    "literal_optional": lambda: lqp.LiteralNode(_int(optional=True), 1),
}


@pytest.mark.parametrize("build", VIOLATIONS.values(), ids=VIOLATIONS.keys())
def test_node_rejects_inconsistent_optional_flags(
    build: Callable[[], object], snapshot: Any
) -> None:
    with pytest.raises(AssertionError) as exc_info:
        build()
    assert str(exc_info.value) == snapshot
