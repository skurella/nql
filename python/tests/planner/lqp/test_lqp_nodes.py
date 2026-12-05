"""LQP nodes check their cardinality invariants on construction."""

from collections.abc import Callable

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
from nql.types.cardinality import Alignment, Axis, Cardinality, Minted
from nql.types.default_catalog import FLOAT, INT
from tests.catalogs import table_alignment


def _sum() -> AggregateFunction:
    function = LIST_FUNCTIONS["sum"]
    assert isinstance(function, AggregateFunction)
    return function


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


a = Axis(table_alignment(), optional=False)
b = Axis(table_alignment(), optional=False)


def ints(*cardinality: Axis) -> lqp.ScanNode:
    return lqp.ScanNode(
        output_type=NqlType(INT, cardinality=cardinality, optional=False), key="ints"
    )


def floats(*cardinality: Axis) -> lqp.ScanNode:
    return lqp.ScanNode(
        output_type=NqlType(FLOAT, cardinality=cardinality, optional=False), key="floats"
    )


def bools(*cardinality: Axis) -> lqp.ScanNode:
    return lqp.ScanNode(
        output_type=NqlType(BOOL, cardinality=cardinality, optional=False), key="bools"
    )


def rows(*cardinality: Axis) -> lqp.ScanNode:
    return lqp.ScanNode(output_type=row_type(cardinality), key="rows")


def row_type(cardinality: Cardinality) -> NqlType:
    return NqlType(
        StructType(fields=(FieldDef("x", NqlType(INT, optional=False)),)),
        cardinality=cardinality,
        optional=False,
    )


def group_type(cardinality: Cardinality) -> NqlType:
    return NqlType(
        StructType(
            fields=(
                FieldDef("key", row_type(())),
                FieldDef("value", row_type((Axis(table_alignment(), optional=False),))),
            )
        ),
        cardinality=cardinality,
        optional=False,
    )


def fresh() -> Axis:
    """An axis with a fresh alignment, minted as a filter's rows."""
    return Axis(Alignment(Minted.ROWS), optional=False)


def empty_struct(cardinality: Cardinality) -> NqlType:
    return NqlType(StructType(fields=()), cardinality=cardinality, optional=False)


def key_at(*cardinality: Axis) -> lqp.ProjectionNode:
    source = rows(*cardinality)
    return lqp.ProjectionNode(
        output_type=row_type(cardinality),
        fields=(
            (
                "x",
                lqp.FieldAccessNode(
                    NqlType(INT, cardinality=cardinality, optional=False), source, "x"
                ),
            ),
        ),
        input=source if cardinality else None,
    )


VIOLATIONS: dict[str, tuple[Callable[[], object], str]] = {
    "binary_operands_differ": (
        lambda: lqp.BinaryExprNode(
            NqlType(INT, cardinality=(a,), optional=False),
            BINARY_OPS["+"],
            _binary_signature("+", INT, INT),
            ints(a),
            ints(),
        ),
        "BinaryExprNode left",
    ),
    "binary_operands_at_different_alignments": (
        lambda: lqp.BinaryExprNode(
            NqlType(INT, cardinality=(a,), optional=False),
            BINARY_OPS["+"],
            _binary_signature("+", INT, INT),
            ints(a),
            ints(b),
        ),
        "BinaryExprNode left",
    ),
    "binary_output_differs": (
        lambda: lqp.BinaryExprNode(
            NqlType(INT, optional=False),
            BINARY_OPS["+"],
            _binary_signature("+", INT, INT),
            ints(a),
            ints(a),
        ),
        "BinaryExprNode left",
    ),
    "unary_output_differs": (
        lambda: lqp.UnaryExprNode(
            NqlType(INT, optional=False), UNARY_OPS["-"], _unary_signature("-", INT), ints(a)
        ),
        "UnaryExprNode operand",
    ),
    "field_access_drops_producer_level": (
        lambda: lqp.FieldAccessNode(NqlType(INT, optional=False), rows(a), "x"),
        "FieldAccessNode output",
    ),
    "projection_table_without_input": (
        lambda: lqp.ProjectionNode(row_type((a,)), (("x", ints(a)),), None),
        "table output .* needs an input",
    ),
    "projection_singleton_with_input": (
        lambda: lqp.ProjectionNode(row_type(()), (("x", ints()),), rows()),
        "single-struct output takes no input",
    ),
    "projection_input_differs": (
        lambda: lqp.ProjectionNode(row_type((a,)), (("x", ints(a)),), rows(b)),
        "ProjectionNode input",
    ),
    "projection_with_fields_input_has_more_axes": (
        lambda: lqp.ProjectionNode(row_type((a,)), (("x", ints(a)),), rows(a, b)),
        "ProjectionNode input",
    ),
    "projection_without_fields_input_does_not_start_with_output": (
        lambda: lqp.ProjectionNode(empty_struct((a,)), (), rows(b, a)),
        "does not start with output",
    ),
    "projection_field_drops_output_level": (
        lambda: lqp.ProjectionNode(row_type((a,)), (("x", ints()),), rows(a)),
        "ProjectionNode field 'x'",
    ),
    "projection_field_at_different_alignment": (
        lambda: lqp.ProjectionNode(row_type((a,)), (("x", ints(b)),), rows(a)),
        "ProjectionNode field 'x'",
    ),
    "filter_singleton_input": (
        lambda: lqp.FilterNode(row_type(()), rows(), bools()),
        "FilterNode input has empty cardinality",
    ),
    "filter_predicate_differs": (
        lambda: lqp.FilterNode(row_type((b,)), rows(a), bools()),
        "FilterNode predicate",
    ),
    "filter_predicate_at_different_alignment": (
        lambda: lqp.FilterNode(
            row_type((Axis(table_alignment(), optional=False),)), rows(a), bools(b)
        ),
        "FilterNode predicate",
    ),
    "filter_changes_outer_level": (
        lambda: lqp.FilterNode(row_type((b, fresh())), rows(a, a), bools(a, a)),
        "does not keep the other axes",
    ),
    "filter_changes_inner_level": (
        lambda: lqp.FilterNode(row_type((fresh(), fresh())), rows(a, b), bools(a)),
        "does not keep the other axes",
    ),
    "filter_predicate_not_input_prefix": (
        lambda: lqp.FilterNode(row_type((fresh(), b)), rows(a, b), bools(b)),
        "FilterNode predicate",
    ),
    "filter_mints_an_alignment_of_the_input": (
        lambda: lqp.FilterNode(row_type((b, b)), rows(a, b), bools(a)),
        "does not mint a fresh alignment",
    ),
    "filter_reuses_predicate_alignment": (
        lambda: lqp.FilterNode(row_type((a, b)), rows(a, b), bools(a)),
        "does not mint a fresh alignment for axis 0",
    ),
    "filter_reuses_last_alignment": (
        lambda: lqp.FilterNode(row_type((a,)), rows(a), bools(a)),
        "does not mint a fresh alignment",
    ),
    "filter_reuses_an_outer_alignment": (
        lambda: lqp.FilterNode(row_type((a, a)), rows(a, b), bools(a, b)),
        "does not mint a fresh alignment",
    ),
    "group_value_reuses_input_alignment": (
        lambda: lqp.GroupByNode(
            NqlType(
                StructType(
                    fields=(FieldDef("key", row_type(())), FieldDef("value", row_type((a,))))
                ),
                cardinality=(Axis(table_alignment(), optional=False),),
                optional=False,
            ),
            rows(a),
            key_at(a),
        ),
        "GroupByNode output value",
    ),
    "group_singleton_input": (
        lambda: lqp.GroupByNode(group_type((b,)), rows(), key_at()),
        "is not one axis past its context",
    ),
    "flatten_one_axis_past_context": (
        lambda: lqp.FlattenNode(row_type((Axis(table_alignment(), optional=False),)), rows(a)),
        "does not have two axes past its context",
    ),
    "flatten_changes_context": (
        lambda: lqp.FlattenNode(
            row_type((b, Axis(table_alignment(), optional=False))), rows(a, a, a)
        ),
        "does not have two axes past its context",
    ),
    "flatten_reuses_alignment": (
        lambda: lqp.FlattenNode(row_type((a,)), rows(a, b)),
        "does not mint a fresh alignment",
    ),
    "flatten_changes_element": (
        lambda: lqp.FlattenNode(
            NqlType(INT, (Axis(table_alignment(), optional=False),), optional=False),
            rows(a, b),
        ),
        "differs from input element",
    ),
    "flatten_singleton_output": (
        lambda: lqp.FlattenNode(row_type(()), rows(a, b)),
        "FlattenNode output has empty cardinality",
    ),
    "group_singleton_output": (
        lambda: lqp.GroupByNode(group_type(()), rows(a), key_at(a)),
        "GroupByNode output has empty cardinality",
    ),
    "group_changes_context": (
        lambda: lqp.GroupByNode(
            group_type((b, Axis(table_alignment(), optional=False))),
            rows(a, a),
            key_at(a, a),
        ),
        "is not one axis past its context",
    ),
    "group_input_two_axes_past_context": (
        lambda: lqp.GroupByNode(
            group_type((Axis(table_alignment(), optional=False),)),
            rows(a, b),
            key_at(a, b),
        ),
        "is not one axis past its context",
    ),
    "group_key_differs": (
        lambda: lqp.GroupByNode(group_type((b,)), rows(a), key_at()),
        "GroupByNode key",
    ),
    "group_reuses_last_alignment": (
        lambda: lqp.GroupByNode(group_type((a,)), rows(a), key_at(a)),
        "does not mint a fresh alignment",
    ),
    "group_output_spliced": (
        lambda: lqp.GroupByNode(
            NqlType(
                StructType(
                    fields=(
                        FieldDef("x", NqlType(INT, optional=False)),
                        FieldDef("value", row_type((Axis(table_alignment(), optional=False),))),
                    )
                ),
                cardinality=(b,),
                optional=False,
            ),
            rows(a),
            key_at(a),
        ),
        "are not \\['key', 'value'\\]",
    ),
    "group_key_differs_from_key_element": (
        lambda: lqp.GroupByNode(
            NqlType(
                StructType(
                    fields=(
                        FieldDef("key", NqlType(INT, optional=False)),
                        FieldDef("value", row_type((Axis(table_alignment(), optional=False),))),
                    )
                ),
                cardinality=(b,),
                optional=False,
            ),
            rows(a),
            key_at(a),
        ),
        "is not its key's element",
    ),
    "group_value_not_a_list": (
        lambda: lqp.GroupByNode(
            NqlType(
                StructType(
                    fields=(FieldDef("key", row_type(())), FieldDef("value", row_type(()))),
                ),
                cardinality=(b,),
                optional=False,
            ),
            rows(a),
            key_at(a),
        ),
        "is not a list of structs",
    ),
    "group_value_field_not_in_input": (
        lambda: lqp.GroupByNode(
            NqlType(
                StructType(
                    fields=(
                        FieldDef("key", row_type(())),
                        FieldDef(
                            "value",
                            NqlType(
                                StructType(fields=(FieldDef("y", NqlType(INT, optional=False)),)),
                                (Axis(table_alignment(), optional=False),),
                                optional=False,
                            ),
                        ),
                    ),
                ),
                cardinality=(b,),
                optional=False,
            ),
            rows(a),
            key_at(a),
        ),
        "has fields its input does not",
    ),
    "aggregate_keeps_operand_cardinality": (
        lambda: lqp.AggregateNode(
            NqlType(INT, cardinality=(a,), optional=False),
            _sum(),
            _aggregate_signature(_sum(), INT),
            ints(a),
        ),
        "AggregateNode output",
    ),
    "aggregate_output_not_operand_prefix": (
        lambda: lqp.AggregateNode(
            NqlType(INT, cardinality=(b,), optional=False),
            _sum(),
            _aggregate_signature(_sum(), INT),
            ints(a, a),
        ),
        "AggregateNode output",
    ),
    "aggregate_output_element_differs_from_its_function": (
        lambda: lqp.AggregateNode(
            NqlType(FLOAT, optional=False), _sum(), _aggregate_signature(_sum(), INT), ints(a)
        ),
        "is not what sum gives",
    ),
    "aggregate_signature_not_the_one_declared_for_its_elements": (
        lambda: lqp.AggregateNode(
            NqlType(FLOAT, optional=False), _sum(), _aggregate_signature(_sum(), FLOAT), ints(a)
        ),
        "is not the one sum declares",
    ),
    "binary_signature_of_another_operator": (
        lambda: lqp.BinaryExprNode(
            NqlType(INT, optional=False),
            BINARY_OPS["+"],
            _binary_signature("-", INT, INT),
            ints(),
            ints(),
        ),
        "is not one of",
    ),
    "binary_signature_does_not_take_its_operands": (
        lambda: lqp.BinaryExprNode(
            NqlType(INT, optional=False),
            BINARY_OPS["+"],
            _binary_signature("+", INT, INT),
            ints(),
            floats(),
        ),
        "does not take its operands",
    ),
    "binary_output_element_is_not_the_signature_result": (
        lambda: lqp.BinaryExprNode(
            NqlType(FLOAT, optional=False),
            BINARY_OPS["+"],
            _binary_signature("+", INT, INT),
            ints(),
            ints(),
        ),
        "is not its signature's result",
    ),
    "unary_signature_does_not_take_its_operand": (
        lambda: lqp.UnaryExprNode(
            NqlType(FLOAT, optional=False), UNARY_OPS["-"], _unary_signature("-", FLOAT), ints()
        ),
        "does not take its operand",
    ),
    "unary_signature_of_another_operator": (
        lambda: lqp.UnaryExprNode(
            NqlType(BOOL, optional=False), UNARY_OPS["-"], _unary_signature("not", BOOL), bools()
        ),
        "is not one of",
    ),
    "unary_output_element_is_not_the_signature_result": (
        lambda: lqp.UnaryExprNode(
            NqlType(FLOAT, optional=False), UNARY_OPS["-"], _unary_signature("-", INT), ints()
        ),
        "is not its signature's result",
    ),
    # `sum` folds the first axis only, so its elements here are lists.
    "aggregate_kernel_rejects_list_elements": (
        lambda: lqp.AggregateNode(
            NqlType(INT, optional=False), _sum(), _aggregate_signature(_sum(), INT), ints(a, b)
        ),
        "takes a list of scalar elements",
    ),
    "cast_changes_the_cardinality": (
        lambda: lqp.CastNode(
            NqlType(FLOAT, (b,), optional=False), ints(a), NqlType(FLOAT, optional=False), False
        ),
        "differs from operand",
    ),
    "cast_output_element_is_not_the_target": (
        lambda: lqp.CastNode(
            NqlType(INT, (a,), optional=False), ints(a), NqlType(FLOAT, optional=False), False
        ),
        "output element is not its target",
    ),
    "cast_target_has_list_levels": (
        lambda: lqp.CastNode(
            NqlType(FLOAT, (a, b), optional=False),
            ints(a),
            NqlType(FLOAT, (b,), optional=False),
            False,
        ),
        "target has list levels",
    ),
    "cast_of_a_struct": (
        lambda: lqp.CastNode(
            NqlType(FLOAT, (a,), optional=False), rows(a), NqlType(FLOAT, optional=False), False
        ),
        "operand element is not a primitive",
    ),
    "cast_if_before_explicit_casts": (
        lambda: lqp.CastNode(
            NqlType(FLOAT, (a,), optional=True), ints(a), NqlType(FLOAT, optional=True), True
        ),
        "cast_if comes with explicit casts",
    ),
}


@pytest.mark.parametrize(("build", "message"), VIOLATIONS.values(), ids=VIOLATIONS.keys())
def test_node_rejects_inconsistent_cardinality(build: Callable[[], object], message: str) -> None:
    with pytest.raises(AssertionError, match=message):
        build()


def test_projection_without_fields_and_filter_take_rows_from_a_prefix() -> None:
    # The rows of a step over `rows @ (a, b)` whose elements are the lists
    # at axis `b`: one empty struct per row of `(a,)`, and a filter keeping
    # or dropping whole lists by a predicate at `(a,)`.
    lqp.ProjectionNode(empty_struct((a,)), (), rows(a, b))
    lqp.FilterNode(row_type((fresh(), b)), rows(a, b), bools(a))
    c = fresh()
    lqp.ProjectionNode(empty_struct((a, b)), (), rows(a, b, c))
    lqp.FilterNode(row_type((a, fresh(), c)), rows(a, b, c), bools(a, b))
