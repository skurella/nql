"""LQP nodes check whether their outputs may be null against their inputs."""

from collections.abc import Callable
from typing import Any

import pytest

from nql.functions.builtins import BINARY_OPS, LIST_FUNCTIONS, UNARY_OPS
from nql.functions.declarations import AggregateFunction
from nql.planner import lqp
from nql.types import BoolType, FieldDef, FloatType, IntType, NqlType, StructType
from nql.types.cardinality import Alignment, Axis, Minted
from tests.catalog import table_alignment

a = table_alignment()
b = table_alignment()


def _axis(alignment: Alignment, *, optional: bool = False) -> Axis:
    return Axis(alignment, optional=optional)


def _aggregate(name: str) -> AggregateFunction:
    function = LIST_FUNCTIONS[name]
    assert isinstance(function, AggregateFunction)
    return function


def _sum() -> AggregateFunction:
    return _aggregate("sum")


def ints(*axes: Axis, optional: bool = False) -> lqp.ScanNode:
    return lqp.ScanNode(output_type=NqlType(IntType(), axes, optional=optional), key="ints")


def floats(*axes: Axis, optional: bool = False) -> lqp.ScanNode:
    return lqp.ScanNode(output_type=NqlType(FloatType(), axes, optional=optional), key="floats")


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
    "flatten_of_optional_list": lambda: lqp.FlattenNode(
        _int(_axis(Alignment(Minted.ROWS))), ints(_axis(a, optional=True), _axis(b))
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
    "count_folds_optional_list": lambda: lqp.AggregateNode(
        _int(), _aggregate("count"), ints(_axis(a, optional=True))
    ),
    "sum_output_optional": lambda: lqp.AggregateNode(
        _int(optional=True), _aggregate("sum"), ints(_axis(a))
    ),
    "min_output_present": lambda: lqp.AggregateNode(_int(), _aggregate("min"), ints(_axis(a))),
    "literal_optional": lambda: lqp.LiteralNode(_int(optional=True), 1),
    "skip_null_depth_past_cardinality": lambda: lqp.SkipNullNode(
        _int(), ints(optional=True), depth=3
    ),
    "skip_null_input_not_optional": lambda: lqp.SkipNullNode(_int(), ints(), depth=0),
    "skip_null_keeps_optional": lambda: lqp.SkipNullNode(
        _int(_axis(a, optional=True)), ints(_axis(a, optional=True)), depth=0
    ),
    "restore_null_mask_not_optional": lambda: lqp.RestoreNullNode(
        _int(optional=True), ints(), ints(), depth=0
    ),
    "restore_null_off_context": lambda: lqp.RestoreNullNode(
        _int(_axis(b), optional=True), ints(_axis(b)), ints(_axis(a), optional=True), depth=1
    ),
    "restore_null_output_present": lambda: lqp.RestoreNullNode(
        _int(_axis(a)), ints(_axis(a)), ints(_axis(a, optional=True)), depth=0
    ),
    "guard_condition_is_list": lambda: lqp.GuardNode(
        _int(_axis(a)), ints(_axis(a)), bools(_axis(a)), depth=0, kind=lqp.GuardKind.AND
    ),
    "guard_condition_off_context": lambda: lqp.GuardNode(
        _int(_axis(a)), ints(_axis(a)), bools(_axis(b)), depth=1, kind=lqp.GuardKind.AND
    ),
    "guard_value_shorter_than_context": lambda: lqp.GuardNode(
        _int(), ints(), bools(_axis(a)), depth=1, kind=lqp.GuardKind.AND
    ),
    "guard_and_condition_not_bool": lambda: lqp.GuardNode(
        _int(), ints(), ints(), depth=0, kind=lqp.GuardKind.AND
    ),
    "guard_coalesce_condition_not_optional": lambda: lqp.GuardNode(
        _int(), ints(), ints(), depth=0, kind=lqp.GuardKind.COALESCE
    ),
    "guard_skip_null_condition_not_skip_null": lambda: lqp.GuardNode(
        _int(), ints(), ints(optional=True), depth=0, kind=lqp.GuardKind.SKIP_NULL
    ),
    "guard_changes_type": lambda: lqp.GuardNode(
        _int(optional=True), ints(), bools(), depth=0, kind=lqp.GuardKind.OR
    ),
    "coalesce_value_not_optional": lambda: lqp.CoalesceNode(_int(), ints(), ints(), to_float=False),
    "coalesce_drops_fallback_optional": lambda: lqp.CoalesceNode(
        _int(), ints(optional=True), ints(optional=True), to_float=False
    ),
    "coalesce_cardinality_differs": lambda: lqp.CoalesceNode(
        _int(), ints(_axis(a), optional=True), ints(), to_float=False
    ),
    "coalesce_float_without_to_float": lambda: lqp.CoalesceNode(
        NqlType(FloatType(), (), optional=False),
        ints(optional=True),
        floats(),
        to_float=False,
    ),
    "coalesce_to_float_with_nothing_to_convert": lambda: lqp.CoalesceNode(
        _int(), ints(optional=True), ints(), to_float=True
    ),
    "coalesce_element_differs": lambda: lqp.CoalesceNode(
        _int(), bools(optional=True), bools(), to_float=False
    ),
    "has_value_output_not_bool": lambda: lqp.HasValueNode(_int(), ints(optional=True)),
    "assert_present_depth_past_cardinality": lambda: lqp.AssertPresentNode(
        _int(), ints(optional=True), depth=3
    ),
    "has_value_operand_not_optional": lambda: lqp.HasValueNode(
        NqlType(BoolType(), (), optional=False), ints()
    ),
    "has_value_output_optional": lambda: lqp.HasValueNode(
        NqlType(BoolType(), (), optional=True), ints(optional=True)
    ),
    "has_value_output_off_context": lambda: lqp.HasValueNode(
        NqlType(BoolType(), (_axis(b),), optional=False), ints(_axis(a), optional=True)
    ),
    "assert_present_operand_not_optional": lambda: lqp.AssertPresentNode(_int(), ints(), depth=0),
    "assert_present_keeps_optional": lambda: lqp.AssertPresentNode(
        _int(optional=True), ints(optional=True), depth=0
    ),
    "assert_present_keeps_list_optional": lambda: lqp.AssertPresentNode(
        _int(_axis(a, optional=True)), ints(_axis(a, optional=True)), depth=0
    ),
}


@pytest.mark.parametrize("build", VIOLATIONS.values(), ids=VIOLATIONS.keys())
def test_node_rejects_inconsistent_optional_flags(
    build: Callable[[], object], snapshot: Any
) -> None:
    with pytest.raises(AssertionError) as exc_info:
        build()
    assert str(exc_info.value) == snapshot
