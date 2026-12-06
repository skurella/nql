from nql.catalog import SchemaCatalog
from nql.planner import ast, lqp
from nql.planner.lqp.builder import Builder
from nql.planner.parser import Parser
from nql.types.cardinality import Axis
from nql.types.default_catalog import INT, TEXT
from nql.types.element import FieldDef, StructType
from nql.types.type import NqlType
from tests.catalogs import table_alignment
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
        NqlType(
            StructType(fields=(FieldDef("value", NqlType(INT, optional=False)),)),
            cardinality=(Axis(table_alignment(), optional=False),),
            optional=False,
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
    assert result_type.cardinality[0] is not input_type.cardinality[0]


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
    assert result_type.cardinality[0] is input_type.cardinality[0]
    assert result_type.cardinality[1] is not input_type.cardinality[1]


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
    assert pre_filter.cardinality[0] is inner_result.cardinality[0]
    assert inner_result.cardinality[0] is outer_result.cardinality[0]
    inner_axes = {
        pre_filter.cardinality[1],
        inner_result.cardinality[1],
        outer_result.cardinality[1],
    }
    assert len(inner_axes) == 3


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
    module_session_type = NqlType(
        StructType(fields=(FieldDef("number", NqlType(INT, optional=False)),)),
        cardinality=(Axis(session_alignment, optional=False),),
        optional=False,
    )
    module_type = NqlType(
        StructType(fields=(FieldDef("sessions", module_session_type),)),
        cardinality=(Axis(module_alignment, optional=False),),
        optional=False,
    )
    lab_record_type = NqlType(
        StructType(fields=(FieldDef("id", NqlType(INT, optional=False)),)),
        cardinality=(Axis(record_alignment, optional=False),),
        optional=False,
    )
    lab_session_type = NqlType(
        StructType(fields=(FieldDef("records", lab_record_type),)),
        cardinality=(Axis(session_alignment, optional=False),),
        optional=False,
    )
    lab_type = NqlType(
        StructType(fields=(FieldDef("sessions", lab_session_type),)),
        cardinality=(Axis(lab_alignment, optional=False),),
        optional=False,
    )
    catalog.register(
        "courses",
        NqlType(
            StructType(
                fields=(
                    FieldDef("modules", module_type),
                    FieldDef("labs", lab_type),
                )
            ),
            cardinality=(Axis(course_alignment, optional=False),),
            optional=False,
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
