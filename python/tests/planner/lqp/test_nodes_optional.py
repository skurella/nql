"""LQP nodes check whether their outputs may be null against their inputs."""

from collections.abc import Callable
from typing import Any

import pytest

from nql.functions.builtins import BINARY_OPS, LIST_FUNCTIONS, UNARY_OPS
from nql.functions.declarations import AggregateFunction
from nql.functions.kernels import (
    AggregateApply,
    BinaryApply,
    Signature,
    UnaryApply,
    matching_signature,
)
from nql.planner import lqp
from nql.types import BOOL, ElementType, FieldDef, NqlType, StructType
from nql.types.cardinality import Alignment, Axis, Minted
from nql.types.default_catalog import FLOAT, INT
from tests.catalogs import table_alignment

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


def _binary_signature(symbol: str, left: ElementType, right: ElementType) -> Signature[BinaryApply]:
    signature = matching_signature(BINARY_OPS[symbol].signatures, (left, right))
    assert signature is not None
    return signature


def _unary_signature(symbol: str, operand: ElementType) -> Signature[UnaryApply]:
    signature = matching_signature(UNARY_OPS[symbol].signatures, (operand,))
    assert signature is not None
    return signature


def _aggregate_signature(
    function: AggregateFunction, element: ElementType
) -> Signature[AggregateApply]:
    """The signature `function` declares for an element of type `element`."""
    match function.signature_for(NqlType(element, optional=False)):
        case Signature() as signature:
            return signature
        case str(message):
            raise AssertionError(message)


def ints(*axes: Axis, optional: bool = False) -> lqp.ScanNode:
    return lqp.ScanNode(output_type=NqlType(INT, axes, optional=optional), key="ints")


def floats(*axes: Axis, optional: bool = False) -> lqp.ScanNode:
    return lqp.ScanNode(output_type=NqlType(FLOAT, axes, optional=optional), key="floats")


def bools(*axes: Axis, optional: bool = False) -> lqp.ScanNode:
    return lqp.ScanNode(output_type=NqlType(BOOL, axes, optional=optional), key="bools")


def _row(*axes: Axis, optional: bool = False) -> NqlType:
    x = FieldDef("x", NqlType(INT, (), optional=False))
    return NqlType(StructType(fields=(x,)), axes, optional=optional)


def rows(*axes: Axis, optional: bool = False) -> lqp.ScanNode:
    return lqp.ScanNode(output_type=_row(*axes, optional=optional), key="rows")


def _int(*axes: Axis, optional: bool = False) -> NqlType:
    return NqlType(INT, axes, optional=optional)


VIOLATIONS: dict[str, Callable[[], object]] = {
    "unary_drops_optional": lambda: lqp.UnaryExprNode(
        _int(), UNARY_OPS["-"], _unary_signature("-", INT), ints(optional=True)
    ),
    "binary_drops_optional": lambda: lqp.BinaryExprNode(
        _int(), BINARY_OPS["+"], _binary_signature("+", INT, INT), ints(optional=True), ints()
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
        _int(), _sum(), _aggregate_signature(_sum(), INT), ints(_axis(a, optional=True))
    ),
    "aggregate_folds_optional_elements": lambda: lqp.AggregateNode(
        _int(), _sum(), _aggregate_signature(_sum(), INT), ints(_axis(a), optional=True)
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
        _int(optional=True), _sum(), _aggregate_signature(_sum(), INT), ints(_axis(a))
    ),
    "min_output_present": lambda: lqp.AggregateNode(
        _int(), _aggregate("min"), _aggregate_signature(_aggregate("min"), INT), ints(_axis(a))
    ),
    "count_folds_optional_list": lambda: lqp.AggregateNode(
        _int(),
        _aggregate("count"),
        _aggregate_signature(_aggregate("count"), INT),
        ints(_axis(a, optional=True)),
    ),
    "literal_optional": lambda: lqp.LiteralNode(_int(optional=True), 1),
    "coalesce_value_not_optional": lambda: lqp.CoalesceNode(_int(), ints(), ints()),
    "coalesce_drops_fallback_optional": lambda: lqp.CoalesceNode(
        _int(), ints(optional=True), ints(optional=True)
    ),
    "coalesce_cardinality_differs": lambda: lqp.CoalesceNode(
        _int(), ints(_axis(a), optional=True), ints()
    ),
    "coalesce_sides_differ": lambda: lqp.CoalesceNode(
        NqlType(FLOAT, (), optional=False), ints(optional=True), floats()
    ),
    "coalesce_element_differs": lambda: lqp.CoalesceNode(_int(), bools(optional=True), bools()),
    "cast_optional_element_to_a_present_target": lambda: lqp.CastNode(
        NqlType(FLOAT, (_axis(a),), optional=False),
        ints(_axis(a), optional=True),
        NqlType(FLOAT, optional=False),
        cast_if=False,
    ),
    "cast_output_optional_differs_from_target": lambda: lqp.CastNode(
        NqlType(FLOAT, (_axis(a),), optional=False),
        ints(_axis(a), optional=True),
        NqlType(FLOAT, optional=True),
        cast_if=False,
    ),
    "has_value_output_not_bool": lambda: lqp.HasValueNode(_int(), ints(optional=True)),
    "assert_present_depth_past_cardinality": lambda: lqp.AssertPresentNode(
        _int(), ints(optional=True), depth=3
    ),
    "has_value_operand_not_optional": lambda: lqp.HasValueNode(
        NqlType(BOOL, (), optional=False), ints()
    ),
    "has_value_output_optional": lambda: lqp.HasValueNode(
        NqlType(BOOL, (), optional=True), ints(optional=True)
    ),
    "has_value_output_off_context": lambda: lqp.HasValueNode(
        NqlType(BOOL, (_axis(b),), optional=False), ints(_axis(a), optional=True)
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
