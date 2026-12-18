"""LQP nodes check their cardinality invariants on construction."""

from collections.abc import Callable

import pytest

from nql.functions.declarations import AggregateFunction
from nql.functions.default_catalog import FUNCTION_CATALOG, SCALAR_FUNCTIONS
from nql.functions.kernels import (
    AggregateSignature,
    ScalarApply,
    ScalarOp,
)
from nql.functions.signatures import Signature, bind_signatures
from nql.planner import lqp
from nql.types.cardinality import Alignment, Axis, Cardinality, Minted
from nql.types.catalog import Conversion
from nql.types.default_catalog import FLOAT, INT, TYPE_CATALOG
from nql.types.element import BOOL, ElementType, FieldDef, StructType
from nql.types.type import NqlType, cardinality_of, relative_field_type, wrap
from tests.catalogs import table_alignment
from tests.functions.signature_lookup import declared_signature, positional


def _over(
    name: str, operand: lqp.LQPNode, depth: int = 0
) -> tuple[AggregateSignature, lqp.LQPNode]:
    """The signature of the aggregate `name` for the elements of `operand`'s
    list along axis `depth`, and `operand`, as `AggregateNode` takes them."""
    function = FUNCTION_CATALOG.function(name)
    assert isinstance(function, AggregateFunction)
    cardinality = cardinality_of(operand.output_type)
    element = relative_field_type(operand.output_type, cardinality[: depth + 1])
    match function.signature_for(element, TYPE_CATALOG):
        case AggregateSignature() as signature:
            return signature, operand
        case str(message):
            raise AssertionError(message)


def _single_for(element: NqlType) -> AggregateSignature:
    """`single`'s signature for `element`."""
    function = FUNCTION_CATALOG.function("single")
    assert isinstance(function, AggregateFunction)
    match function.signature_for(element, TYPE_CATALOG):
        case AggregateSignature() as signature:
            return signature
        case str(message):
            raise AssertionError(message)


def _picked() -> Axis:
    """An axis with a fresh alignment, minted as a picked element's list."""
    return Axis(Alignment(Minted.PICKED), optional=False)


def _two_lists(first: Axis, second: Axis, *cardinality: Axis) -> NqlType:
    """A struct with two list fields, at `cardinality`."""
    return wrap(
        NqlType(
            StructType(
                fields=(
                    FieldDef("xs", wrap(NqlType(INT, optional=False), (first,))),
                    FieldDef("ys", wrap(NqlType(INT, optional=False), (second,))),
                )
            ),
            optional=False,
        ),
        cardinality,
    )


def _sum() -> AggregateFunction:
    function = FUNCTION_CATALOG.function("sum")
    assert isinstance(function, AggregateFunction)
    return function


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


def _undeclared_signature[Declarer: ScalarOp, Apply](
    declarer: Declarer, signature: Signature[Declarer, Apply]
) -> Signature[Declarer, Apply]:
    """`signature`, bound to `declarer`, which does not declare it."""
    bind_signatures(declarer, (signature,))
    return signature


def _aggregate_signature(function: AggregateFunction, element: ElementType) -> AggregateSignature:
    """`function`'s signature for an element of type `element`."""
    match function.signature_for(NqlType(element, optional=False), TYPE_CATALOG):
        case AggregateSignature() as signature:
            return signature
        case str(message):
            raise AssertionError(message)


a = Axis(table_alignment(), optional=False)
b = Axis(table_alignment(), optional=False)


def ints(*cardinality: Axis) -> lqp.ScanNode:
    return lqp.ScanNode(output_type=wrap(NqlType(INT, optional=False), cardinality), key="ints")


def floats(*cardinality: Axis) -> lqp.ScanNode:
    return lqp.ScanNode(output_type=wrap(NqlType(FLOAT, optional=False), cardinality), key="floats")


def bools(*cardinality: Axis) -> lqp.ScanNode:
    return lqp.ScanNode(output_type=wrap(NqlType(BOOL, optional=False), cardinality), key="bools")


def rows(*cardinality: Axis) -> lqp.ScanNode:
    return lqp.ScanNode(output_type=row_type(cardinality), key="rows")


def row_type(cardinality: Cardinality) -> NqlType:
    return wrap(
        NqlType(StructType(fields=(FieldDef("x", NqlType(INT, optional=False)),)), optional=False),
        cardinality,
    )


def group_type(cardinality: Cardinality) -> NqlType:
    return wrap(
        NqlType(
            StructType(
                fields=(
                    FieldDef("key", row_type(())),
                    FieldDef("value", row_type((Axis(table_alignment(), optional=False),))),
                )
            ),
            optional=False,
        ),
        cardinality,
    )


def fresh() -> Axis:
    """An axis with a fresh alignment, minted as a filter's rows."""
    return Axis(Alignment(Minted.ROWS), optional=False)


def literal_axis(*, optional: bool = False) -> Axis:
    """An axis with a fresh alignment, minted by a list literal."""
    return Axis(Alignment(Minted.LITERAL), optional=optional)


def empty_struct(cardinality: Cardinality) -> NqlType:
    return wrap(NqlType(StructType(fields=()), optional=False), cardinality)


def key_at(*cardinality: Axis) -> lqp.StructNode:
    source = rows(*cardinality)
    return lqp.StructNode(
        output_type=row_type(cardinality),
        fields=(
            (
                "x",
                lqp.FieldAccessNode(wrap(NqlType(INT, optional=False), cardinality), source, "x"),
            ),
        ),
    )


VIOLATIONS: dict[str, tuple[Callable[[], object], str]] = {
    "binary_operands_differ": (
        lambda: lqp.FunctionNode(
            wrap(NqlType(INT, optional=False), (a,)),
            _binary_signature("+", INT, INT),
            (ints(a), ints()),
        ),
        "FunctionNode argument",
    ),
    "binary_operands_at_different_alignments": (
        lambda: lqp.FunctionNode(
            wrap(NqlType(INT, optional=False), (a,)),
            _binary_signature("+", INT, INT),
            (ints(a), ints(b)),
        ),
        "FunctionNode argument",
    ),
    "binary_output_differs": (
        lambda: lqp.FunctionNode(
            NqlType(INT, optional=False), _binary_signature("+", INT, INT), (ints(a), ints(a))
        ),
        "FunctionNode argument",
    ),
    "unary_output_differs": (
        lambda: lqp.FunctionNode(
            NqlType(INT, optional=False), _unary_signature("-", INT), (ints(a),)
        ),
        "FunctionNode argument",
    ),
    "field_access_drops_producer_level": (
        lambda: lqp.FieldAccessNode(NqlType(INT, optional=False), rows(a), "x"),
        "FieldAccessNode output",
    ),
    "struct_without_fields_per_row": (
        lambda: lqp.StructNode(empty_struct((a,)), ()),
        "a struct without fields is one struct",
    ),
    "struct_field_drops_output_level": (
        lambda: lqp.StructNode(row_type((a,)), (("x", ints()),)),
        "StructNode field 'x'",
    ),
    "struct_field_at_different_alignment": (
        lambda: lqp.StructNode(row_type((a,)), (("x", ints(b)),)),
        "StructNode field 'x'",
    ),
    "projection_value_at_different_alignment": (
        lambda: lqp.ProjectionNode(ints(b).output_type, rows(a), ints(b), 1),
        "ProjectionNode value",
    ),
    "projection_value_shorter_than_its_depth": (
        lambda: lqp.ProjectionNode(ints(a).output_type, rows(a, b), ints(a), 2),
        "ProjectionNode value",
    ),
    "projection_depth_past_input": (
        lambda: lqp.ProjectionNode(ints(a, b).output_type, rows(a), ints(a, b), 2),
        "ProjectionNode depth 2 is past",
    ),
    "projection_output_differs_from_value": (
        lambda: lqp.ProjectionNode(ints(a, b).output_type, rows(a), ints(a), 1),
        "ProjectionNode output is not its value's type",
    ),
    "lift_depth_past_donor": (
        lambda: lqp.LiftNode(ints(a, b).output_type, ints(), rows(a), 0, 2),
        "LiftNode depth 2 is past",
    ),
    "lift_zip_depth_not_below_depth": (
        lambda: lqp.LiftNode(ints(a).output_type, ints(a), rows(a, b), 1, 1),
        "zip_depth 1 leaves no donor level",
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
            wrap(
                NqlType(
                    StructType(
                        fields=(FieldDef("key", row_type(())), FieldDef("value", row_type((a,))))
                    ),
                    optional=False,
                ),
                (Axis(table_alignment(), optional=False),),
            ),
            rows(a),
            key_at(a),
        ),
        "GroupByNode output value",
    ),
    "group_of_an_optional_list_has_present_groups": (
        lambda: lqp.GroupByNode(
            group_type((Axis(table_alignment(), optional=False),)),
            rows(Axis(a.alignment, optional=True)),
            key_at(Axis(a.alignment, optional=True)),
        ),
        "groups list is not optional exactly where its input's is",
    ),
    "group_of_a_present_list_has_optional_groups": (
        lambda: lqp.GroupByNode(
            group_type((Axis(table_alignment(), optional=True),)), rows(a), key_at(a)
        ),
        "groups list is not optional exactly where its input's is",
    ),
    "group_of_optional_elements": (
        lambda: lqp.GroupByNode(
            group_type((Axis(table_alignment(), optional=False),)),
            lqp.ScanNode(wrap(NqlType(row_type(()).kind, optional=True), (a,)), "rows"),
            key_at(a),
        ),
        "GroupByNode input has optional elements",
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
            wrap(NqlType(INT, optional=False), (Axis(table_alignment(), optional=False),)),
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
            wrap(
                NqlType(
                    StructType(
                        fields=(
                            FieldDef("x", NqlType(INT, optional=False)),
                            FieldDef("value", row_type((Axis(table_alignment(), optional=False),))),
                        )
                    ),
                    optional=False,
                ),
                (b,),
            ),
            rows(a),
            key_at(a),
        ),
        "are not \\['key', 'value'\\]",
    ),
    "group_key_differs_from_key_element": (
        lambda: lqp.GroupByNode(
            wrap(
                NqlType(
                    StructType(
                        fields=(
                            FieldDef("key", NqlType(INT, optional=False)),
                            FieldDef("value", row_type((Axis(table_alignment(), optional=False),))),
                        )
                    ),
                    optional=False,
                ),
                (b,),
            ),
            rows(a),
            key_at(a),
        ),
        "is not its key's element",
    ),
    "group_value_not_a_list": (
        lambda: lqp.GroupByNode(
            wrap(
                NqlType(
                    StructType(
                        fields=(FieldDef("key", row_type(())), FieldDef("value", row_type(()))),
                    ),
                    optional=False,
                ),
                (b,),
            ),
            rows(a),
            key_at(a),
        ),
        "is not a list of structs",
    ),
    "group_value_field_not_in_input": (
        lambda: lqp.GroupByNode(
            wrap(
                NqlType(
                    StructType(
                        fields=(
                            FieldDef("key", row_type(())),
                            FieldDef(
                                "value",
                                wrap(
                                    NqlType(
                                        StructType(
                                            fields=(FieldDef("y", NqlType(INT, optional=False)),)
                                        ),
                                        optional=False,
                                    ),
                                    (Axis(table_alignment(), optional=False),),
                                ),
                            ),
                        ),
                    ),
                    optional=False,
                ),
                (b,),
            ),
            rows(a),
            key_at(a),
        ),
        "has fields its input does not",
    ),
    "aggregate_keeps_operand_cardinality": (
        lambda: lqp.AggregateNode(
            wrap(NqlType(INT, optional=False), (a,)),
            _aggregate_signature(_sum(), INT),
            ints(a),
        ),
        "AggregateNode output",
    ),
    "aggregate_output_not_operand_prefix": (
        lambda: lqp.AggregateNode(
            wrap(NqlType(INT, optional=False), (b,)),
            _aggregate_signature(_sum(), INT),
            ints(a),
        ),
        "is not its signature's result",
    ),
    "aggregate_output_is_not_its_signature_result": (
        lambda: lqp.AggregateNode(
            NqlType(FLOAT, optional=False), _aggregate_signature(_sum(), INT), ints(a)
        ),
        "is not its signature's result",
    ),
    "aggregate_signature_is_not_for_its_elements": (
        lambda: lqp.AggregateNode(
            NqlType(FLOAT, optional=False), _aggregate_signature(_sum(), FLOAT), ints(a)
        ),
        "but the folded list's elements are",
    ),
    # Equal to one of `+`'s signatures, but not one of them.
    "binary_signature_its_operator_does_not_declare": (
        lambda: lqp.FunctionNode(
            NqlType(INT, optional=False),
            _undeclared_signature(
                SCALAR_FUNCTIONS["+"],
                Signature(
                    positional(left=INT, right=INT),
                    INT,
                    _binary_signature("+", INT, INT).apply,
                ),
            ),
            (ints(), ints()),
        ),
        "is not one of",
    ),
    "binary_signature_does_not_take_its_operands": (
        lambda: lqp.FunctionNode(
            NqlType(INT, optional=False), _binary_signature("+", INT, INT), (ints(), floats())
        ),
        "does not take its arguments",
    ),
    "signature_takes_more_arguments_than_given": (
        lambda: lqp.FunctionNode(
            NqlType(INT, optional=False), _binary_signature("+", INT, INT), (ints(),)
        ),
        "does not take its arguments",
    ),
    "function_without_arguments": (
        lambda: lqp.FunctionNode(NqlType(INT, optional=False), _unary_signature("-", INT), ()),
        "has no arguments",
    ),
    "binary_output_element_is_not_the_signature_result": (
        lambda: lqp.FunctionNode(
            NqlType(FLOAT, optional=False), _binary_signature("+", INT, INT), (ints(), ints())
        ),
        "is not its signature's result",
    ),
    "unary_signature_does_not_take_its_operand": (
        lambda: lqp.FunctionNode(
            NqlType(FLOAT, optional=False), _unary_signature("-", FLOAT), (ints(),)
        ),
        "does not take its arguments",
    ),
    "unary_signature_its_operator_does_not_declare": (
        lambda: lqp.FunctionNode(
            NqlType(BOOL, optional=False),
            _undeclared_signature(
                SCALAR_FUNCTIONS["not"],
                Signature(positional(operand=BOOL), BOOL, _unary_signature("not", BOOL).apply),
            ),
            (bools(),),
        ),
        "is not one of",
    ),
    "unary_output_element_is_not_the_signature_result": (
        lambda: lqp.FunctionNode(
            NqlType(FLOAT, optional=False), _unary_signature("-", INT), (ints(),)
        ),
        "is not its signature's result",
    ),
    # `single` gives one element: its first lists get fresh alignments,
    # minted as picked, sharing exactly where the element's lists did.
    "single_keeps_the_element_list_alignment": (
        lambda: lqp.AggregateNode(
            wrap(NqlType(INT, optional=False), (b,)), *_over("single", ints(a, b))
        ),
        "AggregateNode does not mint a fresh alignment",
    ),
    "single_renames_to_an_alignment_minted_as_rows": (
        lambda: lqp.AggregateNode(
            wrap(NqlType(INT, optional=False), (fresh(),)), *_over("single", ints(a, b))
        ),
        "AggregateNode list is not minted as picked",
    ),
    "single_renames_two_lists_to_one": (
        lambda: (
            lambda shared: lqp.AggregateNode(
                _two_lists(shared, shared),
                *_over("single", lqp.ScanNode(_two_lists(a, b, a), key="t")),
            )
        )(_picked()),
        "first lists do not share alignments as the result's do",
    ),
    "single_renames_one_list_to_two": (
        lambda: lqp.AggregateNode(
            _two_lists(_picked(), _picked()),
            *_over("single", lqp.ScanNode(_two_lists(b, b, a), key="t")),
        ),
        "first lists do not share alignments as the result's do",
    ),
    "single_output_longer_than_its_operand": (
        lambda: lqp.AggregateNode(
            wrap(NqlType(INT, optional=False), (a, _picked(), b)), *_over("single", ints(a))
        ),
        "leaves nothing of operand",
    ),
    "single_keeps_a_picked_alignment_of_its_operand": (
        lambda: (
            lambda kept: lqp.AggregateNode(
                wrap(NqlType(INT, optional=False), (kept,)), *_over("single", ints(a, kept))
            )
        )(_picked()),
        "AggregateNode does not mint a fresh alignment",
    ),
    "single_changes_whether_a_list_may_be_null": (
        lambda: lqp.AggregateNode(
            wrap(NqlType(INT, optional=False), (Axis(Alignment(Minted.PICKED), optional=True),)),
            *_over("single", ints(a, b)),
        ),
        "is not its signature's result",
    ),
    # A signature that does not match the operand's alignments brings in an
    # alignment from elsewhere.
    "single_output_has_an_alignment_from_elsewhere": (
        lambda: (
            lambda elsewhere: lqp.AggregateNode(
                wrap(NqlType(INT, optional=False), (_picked(), elsewhere)),
                _single_for(wrap(NqlType(INT, optional=False), (b, elsewhere))),
                ints(a, b, b),
            )
        )(Axis(table_alignment(), optional=False)),
        "neither its operand's nor minted here",
    ),
    "single_changes_an_alignment_inside_a_first_list": (
        lambda: lqp.AggregateNode(
            wrap(NqlType(INT, optional=False), (_picked(), fresh())),
            *_over("single", ints(a, b, b)),
        ),
        "changes an alignment inside a first list",
    ),
    "list_literal_without_elements": (
        lambda: lqp.ListLiteralNode(wrap(NqlType(INT, optional=False), (literal_axis(),)), (), 0),
        "has no elements",
    ),
    "list_literal_element_not_at_its_context": (
        lambda: lqp.ListLiteralNode(
            wrap(NqlType(INT, optional=False), (a, literal_axis())), (ints(b),), 1
        ),
        "does not start with its context",
    ),
    "list_literal_elements_of_different_shapes": (
        lambda: lqp.ListLiteralNode(
            wrap(NqlType(INT, optional=False), (literal_axis(),)), (ints(), ints(a)), 0
        ),
        "have no common type",
    ),
    "list_literal_optional_list": (
        lambda: lqp.ListLiteralNode(
            wrap(NqlType(INT, optional=False), (literal_axis(optional=True),)), (ints(),), 0
        ),
        "list is optional",
    ),
    "list_literal_element_optional_where_no_element_is": (
        lambda: lqp.ListLiteralNode(
            wrap(NqlType(INT, optional=True), (literal_axis(),)), (ints(),), 0
        ),
        "not its elements' common type",
    ),
    "list_literal_inner_list_optional_where_no_element_is": (
        lambda: lqp.ListLiteralNode(
            wrap(NqlType(INT, optional=False), (literal_axis(), literal_axis(optional=True))),
            (ints(a),),
            0,
        ),
        "not its elements' common type",
    ),
    "list_literal_axis_minted_as_rows": (
        lambda: lqp.ListLiteralNode(wrap(NqlType(INT, optional=False), (fresh(),)), (ints(),), 0),
        "not minted as literal",
    ),
    "list_literal_keeps_an_element_alignment": (
        lambda: (
            lambda inner: lqp.ListLiteralNode(
                wrap(NqlType(INT, optional=False), (literal_axis(), inner)), (ints(inner),), 0
            )
        )(literal_axis()),
        "does not mint a fresh alignment",
    ),
    "list_literal_mints_one_alignment_for_two_axes": (
        lambda: (
            lambda axis: lqp.ListLiteralNode(
                wrap(NqlType(INT, optional=False), (axis, axis)), (ints(a),), 0
            )
        )(literal_axis()),
        "one alignment for two axes",
    ),
    "list_literal_keeps_an_alignment_inside_a_struct_field": (
        lambda: (
            lambda inner: lqp.ListLiteralNode(
                wrap(
                    NqlType(
                        StructType(
                            fields=(FieldDef("xs", wrap(NqlType(INT, optional=False), (inner,))),)
                        ),
                        optional=False,
                    ),
                    (literal_axis(),),
                ),
                (
                    lqp.ScanNode(
                        NqlType(
                            StructType(
                                fields=(
                                    FieldDef("xs", wrap(NqlType(INT, optional=False), (inner,))),
                                )
                            ),
                            optional=False,
                        ),
                        "s",
                    ),
                ),
                0,
            )
        )(literal_axis()),
        "does not mint a fresh alignment",
    ),
    "cast_changes_the_cardinality": (
        lambda: lqp.CastNode(
            wrap(NqlType(FLOAT, optional=False), (b,)), ints(a), _int_to_float(), False, 0
        ),
        "differs from operand",
    ),
    "cast_output_element_is_not_the_conversions_target": (
        lambda: lqp.CastNode(
            wrap(NqlType(INT, optional=False), (a,)), ints(a), _int_to_float(), False, 1
        ),
        "does not give its output",
    ),
    "cast_conversion_does_not_take_its_operand": (
        lambda: lqp.CastNode(
            wrap(NqlType(FLOAT, optional=False), (a,)), floats(a), _int_to_float(), False, 1
        ),
        "does not take its operand",
    ),
    "cast_depth_is_past_the_operand": (
        lambda: lqp.CastNode(
            wrap(NqlType(FLOAT, optional=False), (a,)), ints(a), _int_to_float(), False, 2
        ),
        "past its operand's cardinality",
    ),
    "cast_changes_an_axis_before_depth": (
        lambda: lqp.CastNode(
            wrap(NqlType(FLOAT, optional=False), (Axis(a.alignment, optional=True),)),
            ints(a),
            _int_to_float(),
            False,
            1,
        ),
        "first `depth` axes",
    ),
    "cast_drops_an_optional_axis": (
        lambda: lqp.CastNode(
            wrap(NqlType(FLOAT, optional=False), (a,)),
            ints(Axis(a.alignment, optional=True)),
            _int_to_float(),
            False,
            0,
        ),
        "drops an optional axis",
    ),
    "cast_without_a_conversion_changes_the_element": (
        lambda: lqp.CastNode(wrap(NqlType(FLOAT, optional=False), (a,)), ints(a), None, False, 1),
        "without a conversion changes its element",
    ),
    "cast_element_is_a_struct": (
        lambda: lqp.CastNode(rows(a).output_type, rows(a), None, False, 1),
        "is not a primitive",
    ),
    "cast_if_is_not_optional_at_depth": (
        lambda: lqp.CastNode(
            wrap(NqlType(FLOAT, optional=False), (a,)), ints(a), _int_to_float(), True, 0
        ),
        "not optional at its depth",
    ),
}


@pytest.mark.parametrize(("build", "message"), VIOLATIONS.values(), ids=VIOLATIONS.keys())
def test_node_rejects_inconsistent_cardinality(build: Callable[[], object], message: str) -> None:
    with pytest.raises(AssertionError, match=message):
        build()


def test_single_renames_lists_that_share_an_alignment_to_one() -> None:
    shared = _picked()
    node = lqp.AggregateNode(
        _two_lists(shared, shared), *_over("single", lqp.ScanNode(_two_lists(b, b, a), key="t"))
    )
    assert node.context_depth == 0


def test_single_keeps_the_context_and_renames_the_element_list() -> None:
    node = lqp.AggregateNode(
        wrap(NqlType(INT, optional=False), (a, _picked(), b)), *_over("single", ints(a, b, b, b), 1)
    )
    assert node.context_depth == 1


def test_projection_lift_and_filter_take_rows_from_a_prefix() -> None:
    # The rows of a step over `rows @ (a, b)` whose elements are the lists
    # at axis `b`: a projection and a lift at `(a,)`, and a filter keeping
    # or dropping whole lists by a predicate at `(a,)`.
    lqp.ProjectionNode(ints(a).output_type, rows(a, b), ints(a), 1)
    lqp.LiftNode(ints(a).output_type, ints(), rows(a, b), 0, 1)
    lqp.FilterNode(row_type((fresh(), b)), rows(a, b), bools(a))
    c = fresh()
    lqp.ProjectionNode(ints(a, b).output_type, rows(a, b, c), ints(a, b), 2)
    lqp.LiftNode(ints(a, b).output_type, ints(), rows(a, b, c), 0, 2)
    lqp.FilterNode(row_type((a, fresh(), c)), rows(a, b, c), bools(a, b))


def test_group_node_accepts_optional_groups_of_an_optional_list() -> None:
    optional_list = Axis(a.alignment, optional=True)
    value = wrap(
        NqlType(StructType(fields=(FieldDef("x", NqlType(INT, optional=False)),)), optional=False),
        (Axis(Alignment(Minted.VALUE), optional=False),),
    )
    groups = wrap(
        NqlType(
            StructType(
                fields=(FieldDef("key", row_type(())), FieldDef("value", value)),
            ),
            optional=False,
        ),
        (Axis(Alignment(Minted.GROUPS), optional=True),),
    )
    lqp.GroupByNode(groups, rows(optional_list), key_at(optional_list))


def test_list_literal_is_optional_where_an_element_is() -> None:
    # `[xs, ys]` at the top level, for `xs: list(int)` and `ys: list(int?)?`:
    # a list of optional lists of optional ints, with fresh alignments.
    optional_ints = lqp.ScanNode(
        wrap(NqlType(INT, optional=True), (Axis(table_alignment(), optional=True),)), "ys"
    )
    lqp.ListLiteralNode(
        wrap(NqlType(INT, optional=True), (literal_axis(), literal_axis(optional=True))),
        (ints(a), optional_ints),
        0,
    )


def test_context_depth_with_a_repeated_alignment() -> None:
    at_top = lqp.AggregateNode(NqlType(INT, optional=False), *_over("count", ints(a, a)))
    assert at_top.context_depth == 0
    per_row = lqp.AggregateNode(
        wrap(NqlType(INT, optional=False), (a,)), *_over("count", ints(a, a), 1)
    )
    assert per_row.context_depth == 1
    picked = lqp.AggregateNode(
        wrap(NqlType(INT, optional=False), (_picked(),)), *_over("single", ints(a, a))
    )
    assert picked.context_depth == 0


def test_single_keeps_an_optional_first_list_optional() -> None:
    optional_lists = lqp.ScanNode(
        wrap(NqlType(INT, optional=False), (a, Axis(table_alignment(), optional=True))), key="t"
    )
    lqp.AggregateNode(
        wrap(NqlType(INT, optional=False), (Axis(Alignment(Minted.PICKED), optional=True),)),
        *_over("single", optional_lists),
    )
