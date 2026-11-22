import pytest

from nql.catalog import SchemaCatalog
from nql.planner import ast, lqp
from nql.planner.lqp.builder import Builder
from nql.planner.parser import Parser
from nql.types import FieldDef, IntType, NqlType, StructType, TextType
from nql.types.cardinality import Axis
from tests.catalog import table_alignment
from tests.conftest import AnnotationChecker, AnnotationErrorChecker
from tests.queries import (
    ACCESS_AND_PROJECTION_QUERIES,
    AGGREGATE_QUERIES,
    BINDER_QUERIES,
    FILTER_QUERIES,
    FLATTEN_QUERIES,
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
    "7 // 2.0",
    "7.0 // 2",
    "7 / 2 // 3",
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
    # A later step of a path does not see an earlier step's names.
    "courses.lectures.{week, s: staff_name}",
    "courses.lectures[week > count(labs)].{week}",
    "{x: 1}.{y: 2, y}",
    # Keyless fields that imply the same name collide.
    "{x: students, x[cohort > 0]}",
    "students.{x: cohort, x[it > 0]}",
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
    # An operator cannot combine two lists, whatever their alignments.
    "students.cohort + students.cohort",
    "courses.{q: lectures.week + lectures.week}",
    "sum(courses.lectures.week * courses.lectures.week)",
    "degrees.{x: years.modules.credits + years.year}",
    "group(results, by: {student_name}).{d: value.grade - value.grade}",
    "group(courses, by: {k: lectures.week + lectures.week})",
    "courses[any(lectures.week > 1 and lectures.week < 3)]",
    "courses.{a: lectures.week, b: a + a}",
    "courses.lectures.week + courses.title",
    "students.cohort = students.cohort",
    "students.cohort > 2023 and students.cohort < 2025",
    "students.cohort[cohort >= 2024]",
    # A table named inside its own filter is the whole table, a list per
    # element: write `students.cohort[it >= 2024]`.
    "students.cohort[students.cohort >= 2024]",
    'courses.lectures[courses.staff_name = "Mead"]',
    "students.cohort[value >= 2024]",
    "students[results.grade > 90]",
    # An operator between two lists is an error, whatever their cardinalities.
    "students.{c: cohort}.c + students.cohort",
    "degrees.{d: it, x: degrees.{a: d.years.year + years.year}}",
    # A filter or `group` of a value that is single per row.
    'courses.{x: title[title = "VLSI Design"]}',
    "courses.{x: lectures.{y: it[week > 1]}}",
    "courses.{x: lectures.{g: group(it)}}",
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
    # A key named like an element field must be that field.
    "group(staff, by: {name: title})",
    "group(results, by: {grade: student_name})",
    "group(results, by: {grade: grade + 1})",
    "group(results, by: {g: grade + 1, grade: g})",
    "group(group(results, by: {student_name}), by: {value: student_name})",
    "group(staff, by: {title: name, title})",
    "group(staff, by: {value: title})",
    # ...including a key written without `name:`.
    "group(courses, by: {lectures.{week}})",
    "group(courses, by: {lectures[week > 1]})",
    "group(group(results, by: {student_name}), by: {*})",
    "group(results, by: {*, grade: grade})",
    # `by:` is a projection's struct: forward references fail.
    "group(results, by: {h: g + 1, g: grade})",
    "group(staff, by: title)",
    # Arguments are checked by the LQP builder, not the parser.
    "group(staff, by: {title}, by: {name})",
    "group(staff, staff, by: {title})",
    "group(by: {title})",
    "group(staff, key: {title})",
    # `into:` is evaluated per group: `value` is not a name, `into:` fields
    # cannot repeat a key, and `into:` is a struct. A nested step
    # rebinds `it`.
    "group(results, by: {student_name}, into: {v: value})",
    "group(results, by: {student_name}, into: {x: it.(r => it)})",
    "group(results, by: {student_name}, into: {student_name: count(it)})",
    "group(results, by: {student_name}, into: count(it))",
    "group(results, by: {student_name}, into: {x: it.{d: grade - avg(it.grade)}})",
    "group(results, by: {student_name}, into: {n: 1}, into: {m: 2})",
    "group(staff, by: {value: title}, into: {n: count(it)})",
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
    "count(lectures)",
    "count(cohort)",
    "sum(sum(students.cohort))",
    "sum(sum(flatten(courses.lectures.week)))",
    "courses.{n: sum(sum(lectures.week))}",
    # An aggregate other than `count` needs scalar elements: over a nested
    # list, flatten first. The hint is given only when flattening would help.
    "sum(courses.lectures.week)",
    "degrees.{c: sum(years.modules.credits)}",
    "any(degrees.years.modules.credits > 20)",
    "group(courses, by: {staff_name}, into: {t: sum(lectures.week)})",
    "sum(courses.lectures.title)",
    "sum(courses.lectures)",
    "degrees.{n: count(years)}.{m: count(n)}",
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
    # Arguments are checked by the LQP builder, not the parser.
    "count()",
    "sum()",
    "foo()",
    "count(students, students)",
    "count(students, by: {cohort})",
    "count(students, a: 1, a: 2)",
    "count(a: 1)",
    "foo(a: 1, a: 1)",
    # Duplicates in every kind of struct.
    "courses.{x: {a: 1, a: 2}}",
    "group(results, by: {student_name}, into: {n: 1, n: 2})",
    "group(results, by: {student_name}, into: {x: {a: 1, a: 2}})",
    # A step acts on the immediate elements of what it follows: here a list
    # of years per degree, so the predicate has a year per year, not one
    # bool per list; after `degrees.years`, `it` is one year; and a binder
    # holds a degree's list of years, so `y.modules` is a list of lists.
    "(degrees.years)[year > 1]",
    "degrees.years.(count(it))",
    "(degrees.years).(y => group(y.modules, by: {credits}))",
]

IT_ANNOTATION_ERROR_QUERIES = [
    # `it` needs an enclosing projection, filter, pipe or struct literal.
    "it",
    # In a struct literal, `it` is `{}`, not an outer value.
    "students.{r: {s: it, n: it.name}}",
    "students | {a: it.name}",
    "term | {a: it.name, w: it.weeks, d: it.weeks * 2}",
    "courses.{x: lectures | {a: count(it)}}",
    "courses.{x: {it => t: it.title}}",
    "{g => a: (g | it).x}",
    # No field can be named `it`.
    "students.it",
    # A non-struct element has no fields: `*` cannot expand it, and its
    # would-be field names are not in scope.
    "students.cohort.{*}",
    "(42).{*}",
    "students.cohort.{c: cohort}",
    # A filter still needs a non-singleton input.
    "(42)[it > 1]",
    # In a body evaluated per element there is no list to filter; in the
    # path `students.cohort[it > 2023]` the bracket filters the cohorts.
    "students.(cohort[it > 2023])",
]

PIPE_ANNOTATION_ERROR_QUERIES = [
    # The left side sees only the enclosing scope.
    "it | 1",
    # A pipe opens no fields.
    "students.{a: name} | a",
    "term | weeks",
    "students | count(name)",
    "{a: 1} | a + 1",
    # `it` is the whole list, so this is an operator between two lists.
    "students.cohort | it + it",
]

FLATTEN_ANNOTATION_ERROR_QUERIES = [
    # One list level past the enclosing context: nothing to flatten.
    "flatten(students)",
    "courses.{x: flatten(lectures)}",
    "flatten(department)",
    "flatten(courses.lectures, by: {week})",
    "flatten(courses.lectures, degrees.years)",
    # The inner flatten leaves one list: nothing left to flatten.
    "flatten(flatten(degrees.years.modules))",
    "flatten(group(flatten(courses.lectures), by: {week}))",
    # `group` groups the immediate elements of its input: over a nested
    # list, flatten first. The hint is given only when flattening would help.
    "group(courses.lectures, by: {week})",
    "degrees.{g: group(years.modules, by: {credits})}",
    "group(courses.lectures.week)",
]

BINDER_ANNOTATION_ERROR_QUERIES = [
    # `it` written directly in a named binder's body names nothing.
    "courses.(c => it.title)",
    "courses.(c => lectures[l => it.week > 1])",
    "courses.lectures[l => it.week > 1]",
    "results[r => it.grade > 90]",
    "courses.{x: lectures.(l => it.week)}",
    "courses.{c => t: it.title}",
    # Names bound inside a body do not leak out of it.
    "courses.(c => title).(c)",
    "(results | rs => count(rs)) + count(rs)",
    "results | rs => count(rs) | n => n + count(rs)",
    # `it` in a function argument under a binder.
    "group(results, by: {student_name}, into: {g => n: count(it)})",
    "group(results, by: {r => k: it.grade})",
    # A struct literal's binder takes the place of `it`.
    "{g => a: it}",
    "results | {g => n: count(it)}",
    "courses.{x: {g => t: it.title}}",
    'courses[c => {g => a: it.title}.a = "x"]',
    "group(results, by: {student_name}, into: {x: {h => n: count(it)}})",
    # Under an outer binder, `it` in a struct literal without one is `{}`.
    "group(results, by: {student_name}, into: {g => x: {n: count(it)}})",
    # A binder's name does not leak out of its struct.
    "group(results, by: {student_name}, into: {g => n: count(g)}).{x: g}",
    "{g => a: 1}.{b: g}",
    # Duplicates under binders.
    "{g => a: 1, a: 2}",
    "group(results, by: {student_name}, into: {g => *, grade: 1})",
]

VALUE_PROJECTION_ANNOTATION_ERROR_QUERIES = [
    # A struct's list fields are still two lists inside a value projection.
    "{a: students.cohort, b: students.cohort}.(a + b)",
    "students.(nope)",
    "students.(it.nope)",
    # Names and `it` do not leak out of a value projection.
    "{x: 1}.(x + 1).(x)",
    "term.(nope)",
    # Nothing to fold: `it` is at the value projection's own rows.
    "students.(count(it))",
]


def _struct_field_value(struct: ast.Struct, name: str) -> ast.Expression:
    for field in struct.fields:
        if isinstance(field, ast.NamedField) and field.name == name:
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


# An error after a comment points at the offending text, not into the comment.
COMMENT_ANNOTATION_ERROR_QUERIES = [
    "-- no such table\nnope",
    "students.{name, -- a comment\n  nope}",
]


@pytest.mark.parametrize("source", COMMENT_ANNOTATION_ERROR_QUERIES)
def test_comment_annotation_error(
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


@pytest.mark.parametrize("source", FLATTEN_ANNOTATION_ERROR_QUERIES)
def test_flatten_annotation_error(
    source: str,
    catalog: SchemaCatalog,
    annotation_error_matches_snapshot: AnnotationErrorChecker,
) -> None:
    assert annotation_error_matches_snapshot(source, catalog)


@pytest.mark.parametrize("source", BINDER_QUERIES)
def test_binder_annotations(
    source: str, catalog: SchemaCatalog, annotation_matches_snapshot: AnnotationChecker
) -> None:
    assert annotation_matches_snapshot(source, catalog)


@pytest.mark.parametrize("source", BINDER_ANNOTATION_ERROR_QUERIES)
def test_binder_annotation_error(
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


@pytest.mark.parametrize("source", FLATTEN_QUERIES)
def test_flatten_annotations(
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
        NqlType(
            StructType(fields=(FieldDef("value", NqlType(IntType(), optional=False)),)),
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
    assert isinstance(node, ast.Path)
    lectures, bracket = node.steps
    assert isinstance(bracket, ast.Bracket)
    input_type = builder.type_of(lectures)
    assert result_type.cardinality[0] is input_type.cardinality[0]
    assert result_type.cardinality[1] is not input_type.cardinality[1]


def test_chained_filter_preserves_outer_axis_and_remints_inner_each_step(
    parser: Parser, catalog: SchemaCatalog
) -> None:
    node = parser.parse('courses.lectures[week > 1][title = "Layout"]')
    builder = Builder(catalog)
    outer_result = builder.build(node).output_type
    assert isinstance(node, ast.Path)
    lectures, inner_filter, outer_filter = node.steps
    assert isinstance(inner_filter, ast.Bracket)
    assert isinstance(outer_filter, ast.Bracket)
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
    assert root.output_type == NqlType(TextType(), optional=False)


def test_catalog_local_binding_shadows_catalog(parser: Parser, catalog: SchemaCatalog) -> None:
    node = parser.parse('{department: "Local Lab", y: department}.y')
    builder = Builder(catalog)
    builder.build(node)
    assert builder.type_of(node) == NqlType(TextType(), optional=False)
    assert isinstance(node, ast.Path)
    assert isinstance(node.start, ast.Struct)
    local_department = _struct_field_value(node.start, "department")
    y_value = _struct_field_value(node.start, "y")
    # `y` is a direct edge to the LQP built for the local `department`.
    assert builder.lqp_of(y_value) is builder.lqp_of(local_department)


@pytest.mark.parametrize("source", ANNOTATION_ERROR_QUERIES)
def test_annotation_error(
    source: str,
    catalog: SchemaCatalog,
    annotation_error_matches_snapshot: AnnotationErrorChecker,
) -> None:
    assert annotation_error_matches_snapshot(source, catalog)


def _repeated_alignment_catalog() -> SchemaCatalog:
    catalog = SchemaCatalog()
    course_alignment = table_alignment()
    module_alignment = table_alignment()
    session_alignment = table_alignment()
    lab_alignment = table_alignment()
    record_alignment = table_alignment()
    module_session_type = NqlType(
        StructType(fields=(FieldDef("number", NqlType(IntType(), optional=False)),)),
        cardinality=(Axis(session_alignment, optional=False),),
        optional=False,
    )
    module_type = NqlType(
        StructType(fields=(FieldDef("sessions", module_session_type),)),
        cardinality=(Axis(module_alignment, optional=False),),
        optional=False,
    )
    lab_record_type = NqlType(
        StructType(fields=(FieldDef("id", NqlType(IntType(), optional=False)),)),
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
