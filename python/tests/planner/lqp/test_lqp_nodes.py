"""LQP nodes check their cardinality invariants on construction."""

from collections.abc import Callable

import pytest

from nql.functions.builtins import BINARY_OPS, LIST_FUNCTIONS, UNARY_OPS
from nql.functions.declarations import AggregateFunction
from nql.planner import lqp
from nql.types import BoolType, FieldDef, IntType, NqlType, StructType
from nql.types.cardinality import Alignment, Axis, Cardinality, Minted
from tests.catalog import table_alignment


def _sum() -> AggregateFunction:
    function = LIST_FUNCTIONS["sum"]
    assert isinstance(function, AggregateFunction)
    return function


a = Axis(table_alignment(), optional=False)
b = Axis(table_alignment(), optional=False)


def ints(*cardinality: Axis) -> lqp.ScanNode:
    return lqp.ScanNode(
        output_type=NqlType(IntType(), cardinality=cardinality, optional=False), key="ints"
    )


def bools(*cardinality: Axis) -> lqp.ScanNode:
    return lqp.ScanNode(
        output_type=NqlType(BoolType(), cardinality=cardinality, optional=False), key="bools"
    )


def rows(*cardinality: Axis) -> lqp.ScanNode:
    return lqp.ScanNode(output_type=row_type(cardinality), key="rows")


def row_type(cardinality: Cardinality) -> NqlType:
    return NqlType(
        StructType(fields=(FieldDef("x", NqlType(IntType(), optional=False)),)),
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
                    NqlType(IntType(), cardinality=cardinality, optional=False), source, "x"
                ),
            ),
        ),
        input=source if cardinality else None,
    )


catalog_axis = Axis(table_alignment(), optional=False)


VIOLATIONS: dict[str, tuple[Callable[[], object], str]] = {
    "binary_operands_differ": (
        lambda: lqp.BinaryExprNode(
            NqlType(IntType(), cardinality=(a,), optional=False), BINARY_OPS["+"], ints(a), ints()
        ),
        "BinaryExprNode left",
    ),
    "binary_operands_at_different_alignments": (
        lambda: lqp.BinaryExprNode(
            NqlType(IntType(), cardinality=(a,), optional=False), BINARY_OPS["+"], ints(a), ints(b)
        ),
        "BinaryExprNode left",
    ),
    "binary_output_differs": (
        lambda: lqp.BinaryExprNode(
            NqlType(IntType(), optional=False), BINARY_OPS["+"], ints(a), ints(a)
        ),
        "BinaryExprNode left",
    ),
    "unary_output_differs": (
        lambda: lqp.UnaryExprNode(NqlType(IntType(), optional=False), UNARY_OPS["-"], ints(a)),
        "UnaryExprNode operand",
    ),
    "lift_regroups_without_a_fresh_alignment": (
        lambda: lqp.LiftNode(
            NqlType(IntType(), cardinality=(a, a, b), optional=False),
            producer=ints(a, b),
            donor=ints(a, a),
            zip_depth=1,
        ),
        "does not mint a fresh regrouped alignment",
    ),
    "lift_regroups_with_a_catalog_alignment": (
        lambda: lqp.LiftNode(
            NqlType(
                IntType(),
                cardinality=(a, a, Axis(table_alignment(), optional=False)),
                optional=False,
            ),
            producer=ints(a, b),
            donor=ints(a, a),
            zip_depth=1,
        ),
        "not minted as regrouped",
    ),
    "field_access_drops_producer_level": (
        lambda: lqp.FieldAccessNode(NqlType(IntType(), optional=False), rows(a), "x"),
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
            NqlType(IntType(), (Axis(table_alignment(), optional=False),), optional=False),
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
                        FieldDef("x", NqlType(IntType(), optional=False)),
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
                        FieldDef("key", NqlType(IntType(), optional=False)),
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
                                StructType(
                                    fields=(FieldDef("y", NqlType(IntType(), optional=False)),)
                                ),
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
            NqlType(IntType(), cardinality=(a,), optional=False), _sum(), ints(a)
        ),
        "AggregateNode output",
    ),
    "aggregate_output_not_operand_prefix": (
        lambda: lqp.AggregateNode(
            NqlType(IntType(), cardinality=(b,), optional=False), _sum(), ints(a, a)
        ),
        "AggregateNode output",
    ),
    # `sum` folds the first axis only, so its elements here are lists.
    "aggregate_kernel_rejects_list_elements": (
        lambda: lqp.AggregateNode(NqlType(IntType(), optional=False), _sum(), ints(a, b)),
        "does not accept list elements",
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


def test_a_lift_that_regroups_mints_its_regrouped_axis() -> None:
    regrouped = Axis(Alignment(Minted.REGROUPED), optional=False)
    lqp.LiftNode(
        NqlType(IntType(), cardinality=(a, a, regrouped), optional=False),
        producer=ints(a, b),
        donor=ints(a, a),
        zip_depth=1,
    )
