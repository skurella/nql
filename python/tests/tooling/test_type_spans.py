from typing import Any

import pytest

from nql.catalog import SchemaCatalog
from nql.planner.lqp.builder import Builder
from nql.planner.lqp.format import TypeFormatter, format_lqp
from nql.planner.parser import Parser
from nql.tooling.type_spans import typed_spans

TYPE_SPAN_QUERIES = [
    "{a: 1, b: a + 1}",
    "students[cohort > 2024].{name}",
    "group(results, by: {student_name}).{student_name, value}",
    "courses.lectures.{week, course_titles: courses.title}",
    "students | count(it)",
    "students.(cohort + 1)",
    "students.{*}",
    "group(results, by: {student_name}).{\n  student_name,\n  total: count(value)\n}",
    "-{x: 1}.x",
    "courses.(c => lectures[l => l.week > 1].{w: week})",
    "courses.lectures[week > 1].{w: week}.w",
    "results | rs => count(rs)",
    "students.cohort.{c => v: c}",
    "group(results, by: {student_name}, into: {n: count(it)})",
    "group(results, by: {r => k: r.grade}, into: {g => n: count(g)})",
    "{g => x: g}",
    "{it => a: 1}",
    "courses.{x: {it => e: it}}",
    "courses.{c => x: {it => a: 1}}",
    "group(results, by: {r => k: {it => g: r.grade, e: it}}, into: {x: {it => e: it}})",
    "courses.{c => w: group(lectures, by: {l => k: l.week}, into: {g => n: count(g)})}",
    "courses.{x: {g => a: g}}",
]


@pytest.mark.parametrize("source", TYPE_SPAN_QUERIES)
def test_typed_spans(source: str, parser: Parser, catalog: SchemaCatalog, snapshot: Any) -> None:
    node = parser.parse(source)
    builder = Builder(catalog)
    builder.build(node)
    formatter = TypeFormatter()
    lines = [
        f"{span!r} {source[span.start : span.end]}: {formatter.format(nql_type)}"
        for span, nql_type in typed_spans(node, builder)
    ]
    assert "\n".join(lines) + "\n" == snapshot


def test_typed_spans_share_alignment_names_with_plan(
    parser: Parser, catalog: SchemaCatalog
) -> None:
    source = "courses.lectures.{week}"
    node = parser.parse(source)
    builder = Builder(catalog)
    lqp_root = builder.build(node)
    # As the playground does: the plan names alignments first, then the
    # hover types reuse those names without changing the plan.
    formatter = TypeFormatter()
    plan = format_lqp(lqp_root, type_formatter=formatter)
    assert plan == format_lqp(lqp_root)
    root_span, root_type = typed_spans(node, builder)[0]
    assert root_span.start == 0
    assert formatter.format(root_type) == "{week: int} @ (A, B)"
    assert "{week: int} @ (A, B)" in plan
