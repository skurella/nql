import pytest

from nql.catalog import SchemaCatalog
from nql.planner import ast
from nql.planner.annotator import Annotator
from nql.planner.parser import Parser
from nql.planner.scope import SchemaResolution, SiblingResolution
from nql.types import Alignment, FieldDef, IntType, StructType, TextType
from tests.conftest import AnnotationChecker, AnnotationErrorChecker
from tests.queries import (
    ACCESS_AND_PROJECTION_QUERIES,
    NESTED_CARDINALITY_QUERIES,
    SCALAR_EXPRESSION_QUERIES,
    SCOPE_QUERIES,
    VALUE_CONSTRUCTION_QUERIES,
)

ADDITIONAL_SCALAR_EXPRESSION_QUERIES = [
    "1 - 2",
    "1.0 + 2",
    "10 / 4.0",
    "10.0 / 4",
    "1 / 1",
    "-1",
    "-1.0",
]

ADDITIONAL_SCOPE_QUERIES = [
    "{x: 1}{a: 1, b: a}",
    "{a: 1, b: {c: a}}",
]

ANNOTATION_ERROR_QUERIES = [
    "{x: 1, x: 2}",
    "{x: 1}.y",
    "{x: 1}.x.z",
    '"x" + 1',
    "true + 1",
    '"a" * 2',
    '-"x"',
    "x",
    "{b: a, a: 1}",
    "{x: 1}{b: c, c: 1}",
    "42{x}",
    "{x: 1}{y}",
    "{x: 1}{x: 1, x: 2}",
    "{x: 1, y: {z: 2}}{z}",
    "{x: 1, y: 2}{*, x: 99}",
    "{x: 1}{x, x}",
    "{a: 1}{}{b: a}",
    "{x: 1}{a: x + 1}{b: x}",
    "1 and true",
    "1 or true",
    "not 1",
    'not "x"',
    '1 < "a"',
    '"a" < "b"',
    "true < false",
    '1 = "a"',
    "1 = true",
    "{x: 1} = {x: 1}",
]


def _struct_field_value(struct: ast.StructLiteral, name: str) -> ast.Expression:
    for field in struct.fields:
        if field.name == name:
            return field.value
    raise KeyError(name)


@pytest.mark.parametrize("source", VALUE_CONSTRUCTION_QUERIES)
def test_value_construction_annotations(
    source: str, catalog: SchemaCatalog, annotation_matches_snapshot: AnnotationChecker
) -> None:
    assert annotation_matches_snapshot(source, catalog)


@pytest.mark.parametrize(
    "source", [*SCALAR_EXPRESSION_QUERIES, *ADDITIONAL_SCALAR_EXPRESSION_QUERIES]
)
def test_scalar_expression_annotations(
    source: str, catalog: SchemaCatalog, annotation_matches_snapshot: AnnotationChecker
) -> None:
    assert annotation_matches_snapshot(source, catalog)


@pytest.mark.parametrize("source", ACCESS_AND_PROJECTION_QUERIES)
def test_access_and_projection_annotations(
    source: str, catalog: SchemaCatalog, annotation_matches_snapshot: AnnotationChecker
) -> None:
    assert annotation_matches_snapshot(source, catalog)


@pytest.mark.parametrize("source", [*SCOPE_QUERIES, *ADDITIONAL_SCOPE_QUERIES])
def test_scope_annotations(
    source: str, catalog: SchemaCatalog, annotation_matches_snapshot: AnnotationChecker
) -> None:
    assert annotation_matches_snapshot(source, catalog)


@pytest.mark.parametrize("source", NESTED_CARDINALITY_QUERIES)
def test_nested_cardinality_annotations(
    source: str, catalog: SchemaCatalog, annotation_matches_snapshot: AnnotationChecker
) -> None:
    assert annotation_matches_snapshot(source, catalog)


def test_catalog_name_resolves_to_registered_type(parser: Parser, catalog: SchemaCatalog) -> None:
    node = parser.parse("department")
    ann = Annotator(catalog)
    ann.annotate(node)
    assert ann.type_of(node) == TextType()
    assert ann.resolution_of(node) == SchemaResolution(key="department", nql_type=TextType())


def test_catalog_local_binding_shadows_catalog(parser: Parser, catalog: SchemaCatalog) -> None:
    node = parser.parse('{department: "Local Lab", y: department}.y')
    ann = Annotator(catalog)
    ann.annotate(node)
    assert ann.type_of(node) == TextType()
    assert isinstance(node, ast.FieldAccess)
    assert isinstance(node.obj, ast.StructLiteral)
    local_department = _struct_field_value(node.obj, "department")
    y_value = _struct_field_value(node.obj, "y")
    assert ann.resolution_of(y_value) == SiblingResolution(local_department)


@pytest.mark.parametrize("source", ANNOTATION_ERROR_QUERIES)
def test_annotation_error(
    source: str,
    catalog: SchemaCatalog,
    annotation_error_matches_snapshot: AnnotationErrorChecker,
) -> None:
    assert annotation_error_matches_snapshot(source, catalog)


def _overlapping_suffix_catalog() -> SchemaCatalog:
    catalog = SchemaCatalog()
    course_alignment = Alignment()
    module_alignment = Alignment()
    session_alignment = Alignment()
    lab_alignment = Alignment()
    record_alignment = Alignment()
    module_session_type = StructType(
        fields=(FieldDef("number", IntType()),),
        cardinality=(session_alignment,),
    )
    module_type = StructType(
        fields=(FieldDef("sessions", module_session_type),),
        cardinality=(module_alignment,),
    )
    lab_record_type = StructType(
        fields=(FieldDef("id", IntType()),),
        cardinality=(record_alignment,),
    )
    lab_session_type = StructType(
        fields=(FieldDef("records", lab_record_type),),
        cardinality=(session_alignment,),
    )
    lab_type = StructType(
        fields=(FieldDef("sessions", lab_session_type),),
        cardinality=(lab_alignment,),
    )
    catalog.register(
        "courses",
        StructType(
            fields=(
                FieldDef("modules", module_type),
                FieldDef("labs", lab_type),
            ),
            cardinality=(course_alignment,),
        ),
        [],
    )
    return catalog


def test_projection_reports_overlapping_cardinality_suffix_as_annotation_error(
    annotation_error_matches_snapshot: AnnotationErrorChecker,
) -> None:
    assert annotation_error_matches_snapshot(
        "courses.modules.sessions{x: courses.labs.sessions.records.id}",
        _overlapping_suffix_catalog(),
    )


def test_struct_literal_reports_overlapping_cardinality_suffix_as_annotation_error(
    annotation_error_matches_snapshot: AnnotationErrorChecker,
) -> None:
    assert annotation_error_matches_snapshot(
        "courses.modules.sessions{wrapped: {x: courses.labs.sessions.records.id}}",
        _overlapping_suffix_catalog(),
    )
