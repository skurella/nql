from typing import Any

import pytest

from nql.catalog import SchemaCatalog
from nql.errors import AnnotationError
from nql.functions.catalog import FunctionCatalog
from nql.functions.kernels import BinaryApply, BinaryOp, UnaryOp
from nql.functions.signatures import Signature
from nql.planner import ast, lqp
from nql.planner.lqp.builder import Builder
from nql.planner.parser import Parser
from nql.types.cardinality import Axis
from nql.types.catalog import Conversion, TypeCatalog
from nql.types.default_catalog import FLOAT, INT, TEXT, DefaultTypeCatalog
from nql.types.element import FieldDef, PrimitiveType, StructType
from nql.types.type import NqlType, cardinality_of, element_kind, element_of, wrap
from nql.values import Value
from tests.catalogs import build_casts_catalog, table_alignment
from tests.conftest import AnnotationChecker, AnnotationErrorChecker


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
    float_and_decimal: tuple[Signature[BinaryOp, BinaryApply], ...] = (
        Signature((FLOAT, FLOAT), FLOAT, _identity_binary),
        Signature((_DECIMAL, _DECIMAL), _DECIMAL, _identity_binary),
    )
    functions = FunctionCatalog(
        {},
        {"+": BinaryOp("+", float_and_decimal, takes_null_and_error_elements=False)},
        {"-": UnaryOp("-", (), takes_null_and_error_elements=False)},
    )
    type_catalog = _type_catalog((INT, FLOAT), (INT, _DECIMAL))
    with pytest.raises(AnnotationError, match="operator '\\+' is ambiguous for these types"):
        _build("1 + 1", parser, functions=functions, type_catalog=type_catalog)
    plan = _build("1 + 1.5", parser, functions=functions, type_catalog=type_catalog)
    assert isinstance(plan, lqp.BinaryExprNode)
    assert plan.signature.parameters == (FLOAT, FLOAT)


def _identity_binary(left: Value, right: Value) -> Value:
    return left
