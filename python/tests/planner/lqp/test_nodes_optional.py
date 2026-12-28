"""LQP nodes check whether their outputs may be null against their inputs."""

from collections.abc import Callable
from typing import Any

import pytest

from nql.functions.declarations import AggregateFunction
from nql.functions.default_catalog import FUNCTION_CATALOG, SCALAR_FUNCTIONS
from nql.functions.kernels import (
    AggregateSignature,
    ScalarApply,
    ScalarOp,
)
from nql.functions.signatures import Signature
from nql.planner import lqp
from nql.types.cardinality import Alignment, Axis, Minted
from nql.types.catalog import Conversion
from nql.types.default_catalog import FLOAT, INT, TYPE_CATALOG
from nql.types.element import BOOL, ElementType, FieldDef, StructType
from nql.types.type import NqlType, wrap
from tests.catalogs import table_alignment
from tests.functions.signature_lookup import declared_signature

a = table_alignment()
b = table_alignment()


def _axis(alignment: Alignment, *, optional: bool = False) -> Axis:
    return Axis(alignment, optional=optional)


def _aggregate(name: str) -> AggregateFunction:
    function = FUNCTION_CATALOG.function(name)
    assert isinstance(function, AggregateFunction)
    return function


def _sum() -> AggregateFunction:
    return _aggregate("sum")


def _int_to_float() -> Conversion:
    """The default type catalog's conversion from int to float."""
    conversion = TYPE_CATALOG.conversion(INT, FLOAT)
    assert conversion is not None
    return conversion


def _binary_signature(
    name: str, left: ElementType, right: ElementType
) -> Signature[ScalarOp, ScalarApply]:
    signature = declared_signature(SCALAR_FUNCTIONS[name].signatures, (left, right))
    assert signature is not None
    return signature


def _unary_signature(name: str, operand: ElementType) -> Signature[ScalarOp, ScalarApply]:
    signature = declared_signature(SCALAR_FUNCTIONS[name].signatures, (operand,))
    assert signature is not None
    return signature


def _aggregate_signature(function: AggregateFunction, element: ElementType) -> AggregateSignature:
    """`function`'s signature for an element of type `element`."""
    match function.signature_for(NqlType(element, optional=False), TYPE_CATALOG):
        case AggregateSignature() as signature:
            return signature
        case str(message):
            raise AssertionError(message)


def ints(*axes: Axis, optional: bool = False) -> lqp.ScanNode:
    return lqp.ScanNode(output_type=wrap(NqlType(INT, optional=optional), axes), key="ints")


def floats(*axes: Axis, optional: bool = False) -> lqp.ScanNode:
    return lqp.ScanNode(output_type=wrap(NqlType(FLOAT, optional=optional), axes), key="floats")


def bools(*axes: Axis, optional: bool = False) -> lqp.ScanNode:
    return lqp.ScanNode(output_type=wrap(NqlType(BOOL, optional=optional), axes), key="bools")


def _row(*axes: Axis, optional: bool = False) -> NqlType:
    x = FieldDef("x", NqlType(INT, optional=False))
    return wrap(NqlType(StructType(fields=(x,)), optional=optional), axes)


def rows(*axes: Axis, optional: bool = False) -> lqp.ScanNode:
    return lqp.ScanNode(output_type=_row(*axes, optional=optional), key="rows")


def _int(*axes: Axis, optional: bool = False) -> NqlType:
    return wrap(NqlType(INT, optional=optional), axes)


VIOLATIONS: dict[str, Callable[[], object]] = {
    "unary_drops_optional": lambda: lqp.FunctionNode(
        _int(), _unary_signature("-", INT), (ints(optional=True),)
    ),
    "binary_drops_optional": lambda: lqp.FunctionNode(
        _int(), _binary_signature("+", INT, INT), (ints(optional=True), ints())
    ),
    "field_access_drops_optional": lambda: lqp.FieldAccessNode(_int(), rows(optional=True), "x"),
    "lift_drops_optional": lambda: lqp.LiftNode(
        _int(_axis(a)), ints(optional=True), ints(_axis(a)), 0, 1
    ),
    "struct_output_optional": lambda: lqp.StructNode(_row(optional=True), (("x", ints()),)),
    "filter_drops_element_optional": lambda: lqp.FilterNode(
        _int(_axis(b)), ints(_axis(a), optional=True), bools(_axis(a))
    ),
    "filter_drops_list_optional": lambda: lqp.FilterNode(
        _int(_axis(b)), ints(_axis(a, optional=True)), bools(_axis(a, optional=True))
    ),
    "filter_on_optional_predicate": lambda: lqp.FilterNode(
        _int(_axis(b)), ints(_axis(a)), bools(_axis(a), optional=True)
    ),
    "aggregate_of_optional_list_is_present": lambda: lqp.AggregateNode(
        _int(), _aggregate_signature(_sum(), INT), ints(_axis(a, optional=True))
    ),
    "aggregate_folds_optional_elements": lambda: lqp.AggregateNode(
        _int(), _aggregate_signature(_sum(), INT), ints(_axis(a), optional=True)
    ),
    "flatten_of_optional_list_is_present": lambda: lqp.FlattenNode(
        _int(_axis(Alignment(Minted.ROWS))), ints(_axis(a, optional=True), _axis(b))
    ),
    "flatten_context_list_optional_of_a_present_list": lambda: lqp.FlattenNode(
        _int(_axis(a, optional=True), _axis(Alignment(Minted.ROWS))),
        ints(_axis(a), _axis(b), _axis(b)),
    ),
    "flatten_drops_element_optional": lambda: lqp.FlattenNode(
        _int(_axis(Alignment(Minted.ROWS))), ints(_axis(a), _axis(b), optional=True)
    ),
    "flatten_output_list_optional_of_a_present_list": lambda: lqp.FlattenNode(
        _int(_axis(Alignment(Minted.ROWS), optional=True)), ints(_axis(a), _axis(b))
    ),
    "aggregate_output_optional": lambda: lqp.AggregateNode(
        _int(optional=True), _aggregate_signature(_sum(), INT), ints(_axis(a))
    ),
    "min_output_present": lambda: lqp.AggregateNode(
        _int(), _aggregate_signature(_aggregate("min"), INT), ints(_axis(a))
    ),
    "count_of_optional_list_is_present": lambda: lqp.AggregateNode(
        _int(),
        _aggregate_signature(_aggregate("count"), INT),
        ints(_axis(a, optional=True)),
    ),
    "projection_of_an_optional_value_output_present": lambda: lqp.ProjectionNode(
        _int(), ints(optional=True), ints(), 0
    ),
    "projection_of_a_present_value_output_optional": lambda: lqp.ProjectionNode(
        _int(optional=True), ints(), ints(), 0
    ),
    "projection_of_optional_elements_output_present": lambda: lqp.ProjectionNode(
        _int(_axis(a)), ints(_axis(a), optional=True), ints(_axis(a)), 1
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
        NqlType(FLOAT, optional=False), ints(optional=True), floats()
    ),
    "coalesce_element_differs": lambda: lqp.CoalesceNode(_int(), bools(optional=True), bools()),
    "cast_drops_an_optional_list_off_its_depth": lambda: lqp.CastNode(
        wrap(NqlType(FLOAT, optional=False), (_axis(a),)),
        ints(_axis(a, optional=True)),
        conversion=_int_to_float(),
        cast_if=False,
        depth=1,
    ),
    "cast_if_output_not_optional_at_its_depth": lambda: lqp.CastNode(
        wrap(NqlType(FLOAT, optional=False), (_axis(a),)),
        ints(_axis(a)),
        conversion=_int_to_float(),
        cast_if=True,
        depth=1,
    ),
    "has_value_output_not_bool": lambda: lqp.HasValueNode(_int(), ints(optional=True)),
    "cast_depth_past_cardinality": lambda: lqp.CastNode(
        _int(), ints(optional=True), conversion=None, cast_if=False, depth=3
    ),
    "has_value_operand_not_optional": lambda: lqp.HasValueNode(
        NqlType(BOOL, optional=False), ints()
    ),
    "has_value_output_optional": lambda: lqp.HasValueNode(
        NqlType(BOOL, optional=True), ints(optional=True)
    ),
    "has_value_output_off_context": lambda: lqp.HasValueNode(
        wrap(NqlType(BOOL, optional=False), (_axis(b),)), ints(_axis(a), optional=True)
    ),
    "cast_without_conversion_changes_element": lambda: lqp.CastNode(
        NqlType(FLOAT, optional=False), ints(optional=True), conversion=None, cast_if=False, depth=0
    ),
}


@pytest.mark.parametrize("build", VIOLATIONS.values(), ids=VIOLATIONS.keys())
def test_node_rejects_inconsistent_optional_flags(
    build: Callable[[], object], snapshot: Any
) -> None:
    with pytest.raises(AssertionError) as exc_info:
        build()
    assert str(exc_info.value) == snapshot


def test_nodes_resolve_optional_elements_below_the_context() -> None:
    # `has_value`, `??` and `!` on a list's optional elements, at top level:
    # each node's checks accept a level below the context.
    lqp.HasValueNode(
        wrap(NqlType(BOOL, optional=False), (_axis(a),)), ints(_axis(a), optional=True)
    )
    lqp.CoalesceNode(_int(_axis(a)), ints(_axis(a), optional=True), ints(_axis(a)))
    lqp.CastNode(
        _int(_axis(a)), ints(_axis(a), optional=True), conversion=None, cast_if=False, depth=1
    )


def test_a_cast_accepts_a_conversion_at_any_depth_and_one_that_drops_the_optional() -> None:
    # A conversion at depth 0 over elements that are lists, which keeps every `?`.
    lqp.CastNode(
        wrap(NqlType(FLOAT, optional=True), (_axis(a, optional=True),)),
        ints(_axis(a, optional=True), optional=True),
        conversion=_int_to_float(),
        cast_if=False,
        depth=0,
    )
    # A conversion that also drops the `?` of the element, at the element's depth.
    lqp.CastNode(
        wrap(NqlType(FLOAT, optional=False), (_axis(a),)),
        ints(_axis(a), optional=True),
        conversion=_int_to_float(),
        cast_if=False,
        depth=1,
    )


def test_a_cast_if_makes_its_output_optional_at_depth() -> None:
    lqp.CastNode(
        wrap(NqlType(FLOAT, optional=True), (_axis(a),)),
        ints(_axis(a)),
        conversion=_int_to_float(),
        cast_if=True,
        depth=1,
    )
    lqp.CastNode(
        wrap(NqlType(FLOAT, optional=False), (_axis(a, optional=True),)),
        ints(_axis(a)),
        conversion=_int_to_float(),
        cast_if=True,
        depth=0,
    )


def test_a_cast_if_over_an_operand_that_is_already_optional_at_depth() -> None:
    lqp.CastNode(
        wrap(NqlType(FLOAT, optional=True), (_axis(a),)),
        ints(_axis(a), optional=True),
        conversion=_int_to_float(),
        cast_if=True,
        depth=1,
    )


def test_a_cast_may_add_or_drop_an_optional_at_and_below_its_depth() -> None:
    # A conversion that adds a `?` at depth, and one that adds it below.
    lqp.CastNode(
        wrap(NqlType(FLOAT, optional=True), (_axis(a),)),
        ints(_axis(a)),
        conversion=_int_to_float(),
        cast_if=False,
        depth=1,
    )
    lqp.CastNode(
        wrap(NqlType(FLOAT, optional=True), (_axis(a),)),
        ints(_axis(a)),
        conversion=_int_to_float(),
        cast_if=False,
        depth=0,
    )
    # Without a conversion: a cast that keeps every `?`, one that adds a `?`
    # (`cast_if`), and one that drops the element's `?` below its depth.
    lqp.CastNode(_int(optional=True), ints(optional=True), conversion=None, cast_if=False, depth=0)
    lqp.CastNode(
        wrap(NqlType(INT, optional=True), (_axis(a),)),
        ints(_axis(a), optional=True),
        conversion=None,
        cast_if=True,
        depth=1,
    )
    lqp.CastNode(
        wrap(NqlType(INT, optional=False), (_axis(a),)),
        ints(_axis(a), optional=True),
        conversion=None,
        cast_if=False,
        depth=0,
    )
