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
    AGGREGATE_QUERIES,
    FILTER_QUERIES,
    GROUP_BY_QUERIES,
    IT_QUERIES,
    NESTED_CARDINALITY_QUERIES,
    PIPE_QUERIES,
    SCALAR_EXPRESSION_QUERIES,
    SCOPE_QUERIES,
    VALUE_CONSTRUCTION_QUERIES,
    VALUE_PROJECTION_QUERIES,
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
    "{x: 1}.{a: 1, b: a}",
    "{a: 1, b: {c: a}}",
]

ANNOTATION_ERROR_QUERIES = [
    "{x: 1, x: 2}",
    "{x: 1}.y",
    "{x: 1}.x.z",
    '"x" + 1',
    "true + 1",
    '"a" * 2',
    '"a" % 2',
    "true % 2",
    '1 % "a"',
    '-"x"',
    "x",
    "{b: a, a: 1}",
    "{x: 1}.{b: c, c: 1}",
    "(42).{x}",
    "{x: 1}.{y}",
    "{x: 1}.{x: 1, x: 2}",
    "{x: 1, y: {z: 2}}.{z}",
    "{x: 1, y: 2}.{*, x: 99}",
    "{x: 1}.{x, x}",
    "{a: 1}.{}.{b: a}",
    "{x: 1}.{a: x + 1}.{b: x}",
    "{x: 1}.{a: x}.{x}",
    "{x: 1}.{y: 2, y}",
    # Items without `name:` that imply the same name collide.
    "{a: {x: 1}, b: {x: 2}}.{a.x, b.x}",
    "{a: {x: 1}, b: {x: 2}, a.x, b.x}",
    "{x: 1}.{*, x}",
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
    "{x: 1}[x = 1]",
    "students[cohort]",
    "students.cohort + students[cohort >= 2024].cohort",
    "courses.lectures.week + courses.lectures[week > 1].week",
    "students.cohort[cohort >= 2024]",
    "students.cohort[value >= 2024]",
    "students[results.grade > 90]",
    "group({x: 1}, by: {x})",
    "group(students.cohort, by: {cohort})",
    "group(staff, by: {missing})",
    "group(staff, by: {title, title})",
    "group(staff, by: {*, title})",
    "group(results, by: {student_name}).{grade}",
    # The key's fields are not in `value` rows, and do not resolve across the
    # projection boundary.
    "group(results, by: {student_name}).{student_name, names: value.student_name}",
    "group(results, by: {student_name}).value.{student_name}",
    "group(staff, by: {value})",
    # A key named like an element field must read that field.
    "group(staff, by: {name: title})",
    "group(results, by: {grade: student_name})",
    "group(results, by: {grade: grade + 1})",
    "group(group(results, by: {student_name}), by: {value: student_name})",
    "group(staff, by: {title: name, title})",
    "group(staff, by: {value: title})",
    # A key without `name:` named like an element field must still read that
    # field as a bare name.
    "group(courses, by: {lectures.{week}})",
    "group(courses.lectures, by: {courses.title})",
    "group(group(results, by: {student_name}), by: {*})",
    "group(results, by: {*, grade: grade})",
    # `by:` is a projection body: forward references fail, and an aggregate
    # in it folds against the grouped element.
    "group(results, by: {h: g + 1, g: grade})",
    "group(results, by: {n: count(results)})",
    "group(staff, by: title)",
    # Arguments are checked by the annotator, not the parser.
    "group(staff, by: {title}, by: {name})",
    "group(staff, staff, by: {title})",
    "group(by: {title})",
    "group(staff, key: {title})",
    "count(42)",
    "sum(42)",
    "min(42)",
    "max(42)",
    "avg(42)",
    "count({a: 1})",
    "sum({a: 1})",
    "min({a: 1})",
    "max({a: 1})",
    "avg({a: 1})",
    "sum(students.name)",
    "min(students.name)",
    "max(students.name)",
    "avg(students.name)",
    "sum(students)",
    "min(students)",
    "max(students)",
    "avg(students)",
    "sum(students.{flag: cohort >= 2024}.flag)",
    "min(students.{flag: cohort >= 2024}.flag)",
    "max(students.{flag: cohort >= 2024}.flag)",
    "avg(students.{flag: cohort >= 2024}.flag)",
    "any(students.cohort)",
    "all(students.name)",
    "any(students)",
    "any(true)",
    "all(1 = 1)",
    "any(any(students.cohort > 0))",
    "students[any(students.cohort > 2000)]",
    "count(lectures)",
    "count(cohort)",
    "sum(sum(courses.lectures.week))",
    "courses.{n: sum(sum(lectures.week))}",
    "degrees.{n: count(years)}.{m: count(n)}",
    # Known limitation: a path rooted at the context's own table shares the
    # row's alignment, so there is nothing left to fold.
    "students[cohort = max(students.cohort)].{name}",
    "courses.{n: count(courses)}",
    # A value of an enclosing row cannot be used inside a projection over an
    # unrelated input yet: the body runs once, so it would be the whole column.
    "courses.{t: title, x: students.{n: t}}",
    'students.{x: results.{n: name}}.{y: x.{b: n = "Ada"}}',
    "students.{x: group(results, by: {name})}",
    "students.{x: group(results, by: {k: it.grade, j: cohort})}",
    "students[count(results.{n: name}) > 0]",
    # Items without `name:` are bindings like any other.
    "students.{results.{name}}",
    "degrees.years.{degrees}",
    # The same holds for a value projection's result.
    "students.(results.({n: name}))",
    "degrees.years.(degrees)",
    "courses.{x: students.(title)}",
    "students.{x: results.{n: {a: name}}}",
    "students.{x: {a: 1}.{n: cohort}}",
    "students.{x: results.{y: {a: 1}.{n: name}}}",
    # An ancestor row embedded in its own child row repeats the child's axis.
    "degrees.years.{d: degrees}",
    'courses.lectures.{x: courses[staff_name = "Nyquist"]}',
    # `it` bound to a sibling is a value of the enclosing row like any other.
    "students.{s: it, x: results.{n: s}}",
    # Function names are ordinary names outside call position...
    "count",
    "count.x",
    "count[1]",
    "{x: summary}",
    "group",
    "any",
    # ...and a call even when a field of that name is in scope.
    "{count: 1}.{n: count(count)}",
    # Only a known function can be called; a field cannot be called. The
    # name is resolved before the arguments, so the first unknown function
    # in source order is reported.
    "foo(1)",
    "foo(missing)",
    "COUNT(students)",
    "group_by(x)",
    "{x: 1}.{y: x(1)}",
    "{x: 1, y: x (1)}",
    "{f: 1}.{y: f\n(1)}",
    "foo(bar(1))",
    "{a: foo(1), b: bar(2)}",
    "baz(1) + count(foo(2))",
    # Arguments are checked by the annotator, not the parser.
    "count()",
    "sum()",
    "foo()",
    "count(students, students)",
    "count(students, by: {cohort})",
    "count(students, a: 1, a: 2)",
    "count(a: 1)",
    "foo(a: 1, a: 1)",
    # `*` needs an input to expand.
    "{*}",
    "{a: 1, *}",
    "courses.{x: {*}}",
]

IT_ANNOTATION_ERROR_QUERIES = [
    # `it` needs an enclosing projection, filter or pipe; a struct literal does
    # not bind it, and it does not leak out of a projection.
    "it",
    "{a: it}",
    "{a: students.{s: it}, b: it}",
    # No field can be named `it`.
    "students.it",
    # A non-struct element has no fields: `*` cannot expand it, and its
    # would-be field names are not in scope.
    "students.cohort.{*}",
    "(42).{*}",
    "students.cohort.{c: cohort}",
    # A filter still needs a non-singleton input.
    "(42)[it > 1]",
]

PIPE_ANNOTATION_ERROR_QUERIES = [
    # The left side sees only the enclosing scope.
    "it | 1",
    # A pipe opens no fields.
    "students.{a: name} | a",
    "term | weeks",
    "students | count(name)",
    "{a: 1} | a + 1",
]

VALUE_PROJECTION_ANNOTATION_ERROR_QUERIES = [
    "students.(nope)",
    "students.(it.nope)",
    # Names and `it` do not leak out of a value projection.
    "{x: 1}.(x + 1).(x)",
    "{a: students.(it), b: it}",
    "term.(nope)",
    # Nothing to fold: `it` is at the value projection's own rows.
    "students.(count(it))",
]


def _struct_field_value(struct: ast.StructLiteral, name: str) -> ast.Expression:
    for field in struct.fields:
        if isinstance(field, ast.StructItem) and field.name == name:
            return field.expr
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


@pytest.mark.parametrize("source", FILTER_QUERIES)
def test_filter_annotations(
    source: str, catalog: SchemaCatalog, annotation_matches_snapshot: AnnotationChecker
) -> None:
    assert annotation_matches_snapshot(source, catalog)


@pytest.mark.parametrize("source", IT_QUERIES)
def test_it_annotations(
    source: str, catalog: SchemaCatalog, annotation_matches_snapshot: AnnotationChecker
) -> None:
    assert annotation_matches_snapshot(source, catalog)


@pytest.mark.parametrize("source", IT_ANNOTATION_ERROR_QUERIES)
def test_it_annotation_error(
    source: str,
    catalog: SchemaCatalog,
    annotation_error_matches_snapshot: AnnotationErrorChecker,
) -> None:
    assert annotation_error_matches_snapshot(source, catalog)


@pytest.mark.parametrize("source", PIPE_QUERIES)
def test_pipe_annotations(
    source: str, catalog: SchemaCatalog, annotation_matches_snapshot: AnnotationChecker
) -> None:
    assert annotation_matches_snapshot(source, catalog)


@pytest.mark.parametrize("source", VALUE_PROJECTION_QUERIES)
def test_value_projection_annotations(
    source: str, catalog: SchemaCatalog, annotation_matches_snapshot: AnnotationChecker
) -> None:
    assert annotation_matches_snapshot(source, catalog)


@pytest.mark.parametrize("source", PIPE_ANNOTATION_ERROR_QUERIES)
def test_pipe_annotation_error(
    source: str,
    catalog: SchemaCatalog,
    annotation_error_matches_snapshot: AnnotationErrorChecker,
) -> None:
    assert annotation_error_matches_snapshot(source, catalog)


@pytest.mark.parametrize("source", VALUE_PROJECTION_ANNOTATION_ERROR_QUERIES)
def test_value_projection_annotation_error(
    source: str,
    catalog: SchemaCatalog,
    annotation_error_matches_snapshot: AnnotationErrorChecker,
) -> None:
    assert annotation_error_matches_snapshot(source, catalog)


@pytest.mark.parametrize("source", GROUP_BY_QUERIES)
def test_group_by_annotations(
    source: str, catalog: SchemaCatalog, annotation_matches_snapshot: AnnotationChecker
) -> None:
    assert annotation_matches_snapshot(source, catalog)


@pytest.mark.parametrize("source", AGGREGATE_QUERIES)
def test_aggregate_annotations(
    source: str, catalog: SchemaCatalog, annotation_matches_snapshot: AnnotationChecker
) -> None:
    assert annotation_matches_snapshot(source, catalog)


def test_group_by_rejects_value_key_conflict(
    annotation_error_matches_snapshot: AnnotationErrorChecker,
) -> None:
    catalog = SchemaCatalog()
    catalog.register(
        "rows",
        StructType(fields=(FieldDef("value", IntType()),), cardinality=(Alignment(),)),
        [{"value": 1}],
    )
    assert annotation_error_matches_snapshot("group(rows, by: {value})", catalog)


def test_filter_mints_fresh_alignment_for_filtered_axis(
    parser: Parser, catalog: SchemaCatalog
) -> None:
    node = parser.parse("students[cohort >= 2024]")
    annotator = Annotator(catalog)
    result_type = annotator.annotate(node)
    input_type = catalog.get_type("students")
    assert isinstance(result_type, StructType)
    assert isinstance(input_type, StructType)
    assert result_type.cardinality[0] is not input_type.cardinality[0]


def test_nested_filter_preserves_outer_alignment_and_mints_inner_alignment(
    parser: Parser, catalog: SchemaCatalog
) -> None:
    node = parser.parse("courses.lectures[week > 1]")
    annotator = Annotator(catalog)
    result_type = annotator.annotate(node)
    assert isinstance(node, ast.Filter)
    input_type = annotator.type_of(node.obj)
    assert isinstance(result_type, StructType)
    assert isinstance(input_type, StructType)
    assert result_type.cardinality[0] is input_type.cardinality[0]
    assert result_type.cardinality[1] is not input_type.cardinality[1]


def test_chained_filter_preserves_outer_axis_and_remints_inner_each_step(
    parser: Parser, catalog: SchemaCatalog
) -> None:
    node = parser.parse('courses.lectures[week > 1][title = "Layout"]')
    annotator = Annotator(catalog)
    outer_result = annotator.annotate(node)
    assert isinstance(node, ast.Filter)
    inner_filter = node.obj
    inner_result = annotator.type_of(inner_filter)
    assert isinstance(inner_filter, ast.Filter)
    pre_filter = annotator.type_of(inner_filter.obj)
    assert isinstance(outer_result, StructType)
    assert isinstance(inner_result, StructType)
    assert isinstance(pre_filter, StructType)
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
        "courses.modules.sessions.{x: courses.labs.sessions.records.id}",
        _overlapping_suffix_catalog(),
    )


def test_struct_literal_reports_overlapping_cardinality_suffix_as_annotation_error(
    annotation_error_matches_snapshot: AnnotationErrorChecker,
) -> None:
    assert annotation_error_matches_snapshot(
        "courses.modules.sessions.{wrapped: {x: courses.labs.sessions.records.id}}",
        _overlapping_suffix_catalog(),
    )


def test_value_projection_reports_overlapping_cardinality_suffix_as_annotation_error(
    annotation_error_matches_snapshot: AnnotationErrorChecker,
) -> None:
    assert annotation_error_matches_snapshot(
        "courses.modules.sessions.(courses.labs.sessions.records.id)",
        _overlapping_suffix_catalog(),
    )
