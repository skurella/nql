"""LQP nodes check their cardinality invariants on construction."""

from collections.abc import Callable

import pytest

from nql.functions.builtins import BINARY_OPS, LIST_FUNCTIONS, UNARY_OPS
from nql.functions.declarations import AggregateFunction
from nql.planner import lqp
from nql.types import BoolType, FieldDef, IntType, NqlType, StructType
from nql.types.cardinality import Alignment, Axis, Cardinality


def _sum() -> AggregateFunction:
    function = LIST_FUNCTIONS["sum"]
    assert isinstance(function, AggregateFunction)
    return function


a = Axis(Alignment())
b = Axis(Alignment())


def ints(*cardinality: Axis) -> lqp.ScanNode:
    return lqp.ScanNode(output_type=NqlType(IntType(), cardinality=cardinality), key="ints")


def bools(*cardinality: Axis) -> lqp.ScanNode:
    return lqp.ScanNode(output_type=NqlType(BoolType(), cardinality=cardinality), key="bools")


def rows(*cardinality: Axis) -> lqp.ScanNode:
    return lqp.ScanNode(output_type=row_type(cardinality), key="rows")


def row_type(cardinality: Cardinality) -> NqlType:
    return NqlType(StructType(fields=(FieldDef("x", NqlType(IntType())),)), cardinality=cardinality)


def group_type(cardinality: Cardinality) -> NqlType:
    return NqlType(
        StructType(
            fields=(
                FieldDef("key", row_type(())),
                FieldDef("value", row_type((Axis(Alignment()),))),
            )
        ),
        cardinality=cardinality,
    )


def key_at(*cardinality: Axis) -> lqp.ProjectionNode:
    source = rows(*cardinality)
    return lqp.ProjectionNode(
        output_type=row_type(cardinality),
        fields=(
            ("x", lqp.FieldAccessNode(NqlType(IntType(), cardinality=cardinality), source, "x")),
        ),
        input=source if cardinality else None,
    )


VIOLATIONS: dict[str, tuple[Callable[[], object], str]] = {
    "binary_operands_differ": (
        lambda: lqp.BinaryExprNode(
            NqlType(IntType(), cardinality=(a,)), BINARY_OPS["+"], ints(a), ints()
        ),
        "BinaryExprNode left",
    ),
    "binary_operands_at_different_alignments": (
        lambda: lqp.BinaryExprNode(
            NqlType(IntType(), cardinality=(a,)), BINARY_OPS["+"], ints(a), ints(b)
        ),
        "BinaryExprNode left",
    ),
    "binary_output_differs": (
        lambda: lqp.BinaryExprNode(NqlType(IntType()), BINARY_OPS["+"], ints(a), ints(a)),
        "BinaryExprNode left",
    ),
    "unary_output_differs": (
        lambda: lqp.UnaryExprNode(NqlType(IntType()), UNARY_OPS["-"], ints(a)),
        "UnaryExprNode operand",
    ),
    "field_access_drops_producer_level": (
        lambda: lqp.FieldAccessNode(NqlType(IntType()), rows(a), "x"),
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
        lambda: lqp.FilterNode(row_type((Axis(Alignment()),)), rows(a), bools(b)),
        "FilterNode predicate",
    ),
    "filter_changes_outer_level": (
        lambda: lqp.FilterNode(row_type((b, Axis(Alignment()))), rows(a, a), bools(a, a)),
        "does not keep the outer levels",
    ),
    "filter_reuses_last_alignment": (
        lambda: lqp.FilterNode(row_type((a,)), rows(a), bools(a)),
        "does not mint a fresh alignment",
    ),
    "group_singleton_input": (
        lambda: lqp.GroupByNode(group_type((b,)), rows(), key_at()),
        "is not one axis past its context",
    ),
    "flatten_one_axis_past_context": (
        lambda: lqp.FlattenNode(row_type((Axis(Alignment()),)), rows(a)),
        "does not have two axes past its context",
    ),
    "flatten_changes_context": (
        lambda: lqp.FlattenNode(row_type((b, Axis(Alignment()))), rows(a, a, a)),
        "does not have two axes past its context",
    ),
    "flatten_reuses_alignment": (
        lambda: lqp.FlattenNode(row_type((a,)), rows(a, b)),
        "does not mint a fresh alignment",
    ),
    "flatten_changes_element": (
        lambda: lqp.FlattenNode(NqlType(IntType(), (Axis(Alignment()),)), rows(a, b)),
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
        lambda: lqp.GroupByNode(group_type((b, Axis(Alignment()))), rows(a, a), key_at(a, a)),
        "is not one axis past its context",
    ),
    "group_input_two_axes_past_context": (
        lambda: lqp.GroupByNode(group_type((Axis(Alignment()),)), rows(a, b), key_at(a, b)),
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
                        FieldDef("x", NqlType(IntType())),
                        FieldDef("value", row_type((Axis(Alignment()),))),
                    )
                ),
                cardinality=(b,),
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
                        FieldDef("key", NqlType(IntType())),
                        FieldDef("value", row_type((Axis(Alignment()),))),
                    )
                ),
                cardinality=(b,),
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
                                StructType(fields=(FieldDef("y", NqlType(IntType())),)),
                                (Axis(Alignment()),),
                            ),
                        ),
                    ),
                ),
                cardinality=(b,),
            ),
            rows(a),
            key_at(a),
        ),
        "has fields its input does not",
    ),
    "aggregate_keeps_operand_cardinality": (
        lambda: lqp.AggregateNode(NqlType(IntType(), cardinality=(a,)), _sum(), ints(a)),
        "AggregateNode output",
    ),
    "aggregate_output_not_operand_prefix": (
        lambda: lqp.AggregateNode(NqlType(IntType(), cardinality=(b,)), _sum(), ints(a, a)),
        "AggregateNode output",
    ),
    # `sum` folds the first axis only, so its elements here are lists.
    "aggregate_kernel_rejects_list_elements": (
        lambda: lqp.AggregateNode(NqlType(IntType()), _sum(), ints(a, b)),
        "does not accept list elements",
    ),
}


@pytest.mark.parametrize(("build", "message"), VIOLATIONS.values(), ids=VIOLATIONS.keys())
def test_node_rejects_inconsistent_cardinality(build: Callable[[], object], message: str) -> None:
    with pytest.raises(AssertionError, match=message):
        build()
