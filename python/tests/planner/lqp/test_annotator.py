from collections.abc import Callable
from typing import Any

import pytest

from nql.catalog import SchemaCatalog
from nql.errors import AnnotationError
from nql.exec.executor import Executor
from nql.functions import default_catalog
from nql.functions.catalog import FunctionCatalog
from nql.functions.declarations import ScalarFunction
from nql.functions.kernels import ScalarApply, ScalarOp
from nql.functions.signatures import Signature
from nql.planner import ast, lqp
from nql.planner.lqp.builder import Builder
from nql.planner.lqp.visitor import LQPVisitor
from nql.planner.parser import Parser
from nql.span import Span
from nql.types.cardinality import Axis
from nql.types.catalog import Conversion, TypeCatalog
from nql.types.default_catalog import FLOAT, INT, TEXT, DefaultTypeCatalog
from nql.types.element import FieldDef, PrimitiveType, StructType
from nql.types.type import NqlType, cardinality_of, element_kind, element_of, wrap
from nql.values import Value
from tests.catalogs import build_casts_catalog, table_alignment
from tests.conftest import AnnotationChecker, AnnotationErrorChecker
from tests.functions.signature_lookup import positional
from tests.functions.variadic import VARIADIC_FUNCTIONS


def _struct_field_value(struct: ast.Struct, name: str) -> ast.Expression:
    for field in struct.fields:
        if isinstance(field, ast.NamedField) and field.name == name:
            return field.expr
    raise KeyError(name)


def test_group_by_rejects_value_key_conflict(
    annotation_error_matches_snapshot: AnnotationErrorChecker,
) -> None:
    catalog = SchemaCatalog()
    catalog.register(
        "rows",
        wrap(
            NqlType(
                StructType(fields=(FieldDef("value", NqlType(INT, optional=False)),)),
                optional=False,
            ),
            (Axis(table_alignment(), optional=False),),
        ),
        [{"value": 1}],
    )
    assert annotation_error_matches_snapshot("group(rows, by: {value})", catalog)


def test_filter_mints_fresh_alignment_for_filtered_axis(
    parser: Parser, catalog: SchemaCatalog
) -> None:
    node = parser.parse("students[cohort >= 2024]")
    builder = Builder(catalog)
    result_type = builder.build(node).output_type
    input_type = catalog.get_type("students")
    assert cardinality_of(result_type)[0].alignment is not cardinality_of(input_type)[0].alignment


def test_nested_filter_preserves_outer_alignment_and_mints_inner_alignment(
    parser: Parser, catalog: SchemaCatalog
) -> None:
    node = parser.parse("courses.lectures[week > 1]")
    builder = Builder(catalog)
    result_type = builder.build(node).output_type
    # `courses.(lectures[week > 1])`
    assert isinstance(node, ast.Dot)
    bracket = node.body
    assert isinstance(bracket, ast.Bracket)
    lectures = bracket.operand
    input_type = builder.type_of(lectures)
    assert cardinality_of(result_type)[0].alignment is cardinality_of(input_type)[0].alignment
    assert cardinality_of(result_type)[1].alignment is not cardinality_of(input_type)[1].alignment


def test_chained_filter_preserves_outer_axis_and_remints_inner_each_step(
    parser: Parser, catalog: SchemaCatalog
) -> None:
    node = parser.parse('courses.lectures[week > 1][title = "Layout"]')
    builder = Builder(catalog)
    outer_result = builder.build(node).output_type
    # `courses.(lectures[week > 1][title = "Layout"])`
    assert isinstance(node, ast.Dot)
    outer_filter = node.body
    assert isinstance(outer_filter, ast.Bracket)
    inner_filter = outer_filter.operand
    assert isinstance(inner_filter, ast.Bracket)
    lectures = inner_filter.operand
    inner_result = builder.type_of(inner_filter)
    pre_filter = builder.type_of(lectures)
    assert cardinality_of(pre_filter)[0].alignment is cardinality_of(inner_result)[0].alignment
    assert cardinality_of(inner_result)[0].alignment is cardinality_of(outer_result)[0].alignment
    inner_alignments = {
        cardinality_of(pre_filter)[1].alignment,
        cardinality_of(inner_result)[1].alignment,
        cardinality_of(outer_result)[1].alignment,
    }
    assert len(inner_alignments) == 3


def test_catalog_name_resolves_to_registered_type(parser: Parser, catalog: SchemaCatalog) -> None:
    node = parser.parse("department")
    root = Builder(catalog).build(node)
    assert isinstance(root, lqp.ScanNode)
    assert root.key == "department"
    assert root.output_type == NqlType(TEXT, optional=False)


def test_catalog_local_binding_shadows_catalog(parser: Parser, catalog: SchemaCatalog) -> None:
    node = parser.parse('{department: "Local Lab", y: department}.y')
    builder = Builder(catalog)
    builder.build(node)
    assert builder.type_of(node) == NqlType(TEXT, optional=False)
    assert isinstance(node, ast.Dot)
    assert isinstance(node.source, ast.Struct)
    local_department = _struct_field_value(node.source, "department")
    y_value = _struct_field_value(node.source, "y")
    # `y` is a direct edge to the LQP built for the local `department`.
    assert builder.lqp_of(y_value) is builder.lqp_of(local_department)


def _repeated_alignment_catalog() -> SchemaCatalog:
    catalog = SchemaCatalog()
    course_alignment = table_alignment()
    module_alignment = table_alignment()
    session_alignment = table_alignment()
    lab_alignment = table_alignment()
    record_alignment = table_alignment()
    module_session_type = wrap(
        NqlType(
            StructType(fields=(FieldDef("number", NqlType(INT, optional=False)),)), optional=False
        ),
        (Axis(session_alignment, optional=False),),
    )
    module_type = wrap(
        NqlType(StructType(fields=(FieldDef("sessions", module_session_type),)), optional=False),
        (Axis(module_alignment, optional=False),),
    )
    lab_record_type = wrap(
        NqlType(StructType(fields=(FieldDef("id", NqlType(INT, optional=False)),)), optional=False),
        (Axis(record_alignment, optional=False),),
    )
    lab_session_type = wrap(
        NqlType(StructType(fields=(FieldDef("records", lab_record_type),)), optional=False),
        (Axis(session_alignment, optional=False),),
    )
    lab_type = wrap(
        NqlType(StructType(fields=(FieldDef("sessions", lab_session_type),)), optional=False),
        (Axis(lab_alignment, optional=False),),
    )
    catalog.register(
        "courses",
        wrap(
            NqlType(
                StructType(
                    fields=(
                        FieldDef("modules", module_type),
                        FieldDef("labs", lab_type),
                    )
                ),
                optional=False,
            ),
            (Axis(course_alignment, optional=False),),
        ),
        [],
    )
    return catalog


def test_projection_repeats_an_alignment(
    annotation_matches_snapshot: AnnotationChecker,
) -> None:
    # The outer table is whole in every row; its alignments may repeat ones
    # of the context.
    assert annotation_matches_snapshot(
        "courses.modules.sessions.{x: courses.labs.sessions.records.id}",
        _repeated_alignment_catalog(),
    )


def test_struct_literal_repeats_an_alignment(
    annotation_matches_snapshot: AnnotationChecker,
) -> None:
    assert annotation_matches_snapshot(
        "courses.modules.sessions.{wrapped: {x: courses.labs.sessions.records.id}}",
        _repeated_alignment_catalog(),
    )


def test_value_projection_repeats_an_alignment(
    annotation_matches_snapshot: AnnotationChecker,
) -> None:
    assert annotation_matches_snapshot(
        "courses.modules.sessions.(courses.labs.sessions.records.id)",
        _repeated_alignment_catalog(),
    )


# --- implicit casts -------------------------------------------------------------

_DECIMAL = PrimitiveType("decimal")


def _identity(value: Value) -> Value:
    return value


def _type_catalog(*implicit: tuple[PrimitiveType, PrimitiveType]) -> TypeCatalog:
    return DefaultTypeCatalog(
        primitives=(INT, FLOAT, TEXT, _DECIMAL),
        conversions=tuple(
            Conversion(source, target, implicit=True, apply=_identity)
            for source, target in implicit
        ),
    )


def _build(source: str, parser: Parser, **builder_arguments: Any) -> lqp.LQPNode:
    return Builder(build_casts_catalog(), **builder_arguments).build(parser.parse(source))


def test_coalesce_casts_an_optional_fallback(parser: Parser) -> None:
    plan = _build("rows.((bonus * 1.0) ?? bonus)", parser)
    assert isinstance(plan, lqp.CoalesceNode)
    fallback = plan.fallback
    assert isinstance(fallback, lqp.CastNode)
    assert fallback.conversion.target == FLOAT
    assert element_of(fallback.output_type).optional
    assert element_kind(plan.output_type) == FLOAT
    assert element_of(plan.output_type).optional


def test_coalesce_where_each_side_converts_to_the_other_is_ambiguous(parser: Parser) -> None:
    type_catalog = _type_catalog((INT, FLOAT), (FLOAT, INT))
    with pytest.raises(
        AnnotationError, match="'\\?\\?' is ambiguous for these types: each side converts"
    ):
        _build("rows.(bonus ?? weight)", parser, type_catalog=type_catalog)


def test_a_tie_between_operator_signatures_is_ambiguous(parser: Parser) -> None:
    """With `int -> float` and `int -> decimal` both implicit,
    `1 + 1` fits `+` on floats and on decimals alike."""
    float_and_decimal: tuple[Signature[ScalarOp, ScalarApply], ...] = (
        Signature(positional(left=FLOAT, right=FLOAT), FLOAT, _identity_binary),
        Signature(positional(left=_DECIMAL, right=_DECIMAL), _DECIMAL, _identity_binary),
    )
    functions = FunctionCatalog(
        {"+": ScalarFunction("+", float_and_decimal, takes_null_and_error_elements=False)}
    )
    type_catalog = _type_catalog((INT, FLOAT), (INT, _DECIMAL))
    with pytest.raises(AnnotationError, match="operator '\\+' is ambiguous for these types"):
        _build("1 + 1", parser, functions=functions, type_catalog=type_catalog)
    plan = _build("1 + 1.5", parser, functions=functions, type_catalog=type_catalog)
    assert isinstance(plan, lqp.FunctionNode)
    assert plan.signature.parameter_types == (FLOAT, FLOAT)


def test_a_tie_between_signatures_of_a_function_called_by_name_is_ambiguous(
    parser: Parser,
) -> None:
    float_and_decimal: tuple[Signature[ScalarOp, ScalarApply], ...] = (
        Signature(positional(left=FLOAT, right=FLOAT), FLOAT, _identity_binary),
        Signature(positional(left=_DECIMAL, right=_DECIMAL), _DECIMAL, _identity_binary),
    )
    functions = FunctionCatalog(
        {"pick": ScalarFunction("pick", float_and_decimal, takes_null_and_error_elements=False)}
    )
    type_catalog = _type_catalog((INT, FLOAT), (INT, _DECIMAL))
    with pytest.raises(AnnotationError, match="function 'pick' is ambiguous for these types"):
        _build("pick(1, 1)", parser, functions=functions, type_catalog=type_catalog)


def _identity_binary(left: Value, right: Value) -> Value:
    return left


# --- scalar functions -----------------------------------------------------------


def test_minus_is_one_function_of_one_or_two_arguments(parser: Parser) -> None:
    minus = default_catalog.SCALAR_FUNCTIONS["-"]
    assert {len(signature.parameters) for signature in minus.signatures} == {1, 2}
    negation = _build("-1", parser)
    assert isinstance(negation, lqp.FunctionNode)
    assert negation.signature.declared_by is minus
    assert len(negation.arguments) == 1
    subtraction = _build("2 - 1", parser)
    assert isinstance(subtraction, lqp.FunctionNode)
    assert subtraction.signature.declared_by is minus
    assert len(subtraction.arguments) == 2


def test_an_operator_the_catalog_lacks_is_unknown(parser: Parser) -> None:
    with pytest.raises(AnnotationError, match="unknown operator '\\+'"):
        _build("1 + 1", parser, functions=FunctionCatalog({}))


@pytest.mark.parametrize("source", ["and(true, false)", "or(1, 2)"])
def test_an_operator_keyword_names_no_function(parser: Parser, source: str) -> None:
    with pytest.raises(AnnotationError, match="unknown function"):
        _build(source, parser)


def _negate(value: Value) -> Value:
    assert isinstance(value, int)
    return -value


def _subtract(left: Value, right: Value) -> Value:
    assert isinstance(left, int)
    assert isinstance(right, int)
    return left - right


def _functions_with_scalar_calls() -> FunctionCatalog:
    """The default catalog, and `neg` and `sub`: scalar functions called by
    name, `sub` with one argument (negation) or two."""
    neg = ScalarFunction(
        "neg",
        (Signature(positional(operand=INT), INT, _negate),),
        takes_null_and_error_elements=False,
    )
    sub = ScalarFunction(
        "sub",
        (
            Signature(positional(operand=INT), INT, _negate),
            Signature(positional(left=INT, right=INT), INT, _subtract),
        ),
        takes_null_and_error_elements=False,
    )
    return FunctionCatalog(
        {
            **default_catalog.SCALAR_FUNCTIONS,
            **default_catalog.LIST_FUNCTIONS,
            "neg": neg,
            "sub": sub,
        }
    )


@pytest.mark.parametrize(
    ("source", "expected"),
    [
        ("rows.(neg(mark))", [-7, -8]),
        ("rows.mark.(sub(it, 1))", [6, 7]),
        ("sub(10, rows.mark)", [3, 2]),
    ],
)
def test_a_scalar_function_called_by_name_applies_pointwise(
    parser: Parser, source: str, expected: Value
) -> None:
    catalog = build_casts_catalog()
    plan = Builder(catalog, functions=_functions_with_scalar_calls()).build(parser.parse(source))
    assert Executor(catalog).execute(plan) == expected


@pytest.mark.parametrize(
    ("source", "message"),
    [
        ("neg(1, 2)", "function 'neg' takes 1 argument, got 2"),
        ("sub(1, 2, 3)", "function 'sub' takes 1 or 2 arguments, got 3"),
        ("neg(x: 1)", "function 'neg' has no parameter 'x'"),
        ("neg(operand: 1)", "parameter 'operand' of function 'neg' is passed by position"),
        ("sub(1, right: 2)", "parameter 'right' of function 'sub' is passed by position"),
        ("neg(x: 1, x: 2)", "duplicate argument 'x'"),
        ("neg(rows.code)", "function 'neg' not supported for this type"),
        ("sub(1, rows.code)", "function 'sub' not supported for these types"),
    ],
)
def test_a_scalar_function_called_by_name_checks_its_arguments(
    parser: Parser, source: str, message: str
) -> None:
    builder = Builder(build_casts_catalog(), functions=_functions_with_scalar_calls())
    with pytest.raises(AnnotationError, match=message):
        builder.build(parser.parse(source))


def test_a_positional_parameter_cannot_be_given_by_name(parser: Parser) -> None:
    builder = Builder(build_casts_catalog(), functions=_functions_with_scalar_calls())
    message = "parameter 'operand' of function 'count' is passed by position"
    with pytest.raises(AnnotationError, match=message):
        builder.build(parser.parse("count(operand: rows)"))


def test_an_operator_without_a_signature_for_its_operands_is_unknown(parser: Parser) -> None:
    """A catalog whose `-` only subtracts has no unary `-`."""
    minus = ScalarFunction(
        "-",
        (Signature(positional(left=INT, right=INT), INT, _subtract),),
        takes_null_and_error_elements=False,
    )
    functions = FunctionCatalog({"-": minus})
    with pytest.raises(AnnotationError, match="unknown unary operator '-'"):
        _build("-1", parser, functions=functions)
    assert isinstance(_build("2 - 1", parser, functions=functions), lqp.FunctionNode)


def test_not_with_parentheses_is_the_operator(parser: Parser) -> None:
    plan = _build("not(true)", parser)
    assert isinstance(plan, lqp.FunctionNode)
    assert plan.signature.declared_by is default_catalog.SCALAR_FUNCTIONS["not"]


def test_long_operator_chain_visits_each_node_once_per_call(
    parser: Parser, catalog: SchemaCatalog, monkeypatch: pytest.MonkeyPatch
) -> None:
    """A call's span visitor stops at its arguments, so a left-nested chain
    of n operators visits O(n) nodes in all, not O(n^2). The span visitor
    is the only LQP visitor that runs while the builder builds."""
    visited = 0
    original: Callable[[LQPVisitor[None], lqp.LQPNode], None] = LQPVisitor[None].visit

    def counting(self: LQPVisitor[None], node: lqp.LQPNode) -> None:
        nonlocal visited
        visited += 1
        original(self, node)

    monkeypatch.setattr(LQPVisitor, "visit", counting)
    terms = 100
    Builder(catalog).build(parser.parse(" + ".join(["1"] * terms)))
    assert visited <= terms


@pytest.mark.parametrize(
    ("source", "message"),
    [
        ("describe(1)", "function 'describe' takes 0 positional arguments, got 1"),
        ("describe(a: 1, a: 2)", "duplicate argument 'a'"),
        ("describe(a: 1.5)", "function 'describe' not supported for this type"),
        ('describe(a: 1, b: "x")', "function 'describe' not supported for these types"),
        ("describe_after(a: 1)", "function 'describe_after' takes 1 positional argument, got 0"),
        ("describe_after(1, head: 1)", "parameter 'head' of function 'describe_after' is passed"),
        ("describe(a: [1, 2], b: [3])", "cannot be applied between two lists"),
    ],
)
def test_a_call_of_a_variadic_function_checks_its_arguments(
    parser: Parser, source: str, message: str
) -> None:
    builder = Builder(build_casts_catalog(), functions=VARIADIC_FUNCTIONS)
    with pytest.raises(AnnotationError, match=message):
        builder.build(parser.parse(source))


def test_a_call_without_arguments_and_its_lift_have_the_call_s_span(parser: Parser) -> None:
    source = "rows.(describe())"
    builder = Builder(build_casts_catalog(), functions=VARIADIC_FUNCTIONS)
    lift = builder.build(parser.parse(source))
    assert isinstance(lift, lqp.LiftNode)
    assert isinstance(lift.producer, lqp.FunctionNode)
    call_span = Span(source.index("describe"), source.index(")") + 1)
    assert builder.source_span(lift.producer) == call_span
    assert builder.source_span(lift) == call_span


def test_arguments_passed_by_name_are_named_in_the_function_node(parser: Parser) -> None:
    plan = _build("describe_after(5, z: 1, y: 2)", parser, functions=VARIADIC_FUNCTIONS)
    assert isinstance(plan, lqp.FunctionNode)
    assert [parameter.name for parameter in plan.signature.parameters] == ["head", "z", "y"]
    assert plan.signature.declared_by is VARIADIC_FUNCTIONS.function("describe_after")
