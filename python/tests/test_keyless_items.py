import json

import pytest

from nql.catalog import SchemaCatalog
from nql.exec.executor import Executor
from nql.planner.annotator import Annotator
from nql.planner.lqp_builder import Builder
from nql.planner.lqp_format import TypeFormatter, format_lqp
from nql.planner.parser import Parser


def _compile(parser: Parser, catalog: SchemaCatalog, source: str) -> tuple[str, str, str]:
    node = parser.parse(source)
    annotator = Annotator(catalog)
    nql_type = annotator.annotate(node)
    lqp_root = Builder(annotator).build(node)
    result = Executor(catalog).execute(lqp_root)
    return (
        TypeFormatter().format(nql_type),
        format_lqp(lqp_root),
        json.dumps(result, indent=2, sort_keys=True),
    )


# An item without `name:` means the same as its explicitly named spelling.
@pytest.mark.parametrize(
    ("keyless", "named"),
    [
        ("{term.name}", "{name: term.name}"),
        ("{a: {b: {c: 1}}, a.b.c}", "{a: {b: {c: 1}}, c: a.b.c}"),
        ("{a: {b: {c: 1}}, a.b.{c}}", "{a: {b: {c: 1}}, b: a.b.{c}}"),
        ("{term.{name, weeks}}", "{term: term.{name, weeks}}"),
        ("{term.name, n: name}", "{name: term.name, n: name}"),
        ("{a: {b: 1}}.{a.b}", "{a: {b: 1}}.{b: a.b}"),
        ("{a: {b: {c: 1}}}.{a.b.c}", "{a: {b: {c: 1}}}.{c: a.b.c}"),
        ("{a: {x: 1, y: 2}}.{a.{x, y}}", "{a: {x: 1, y: 2}}.{a: a.{x, y}}"),
        ("{a: {b: {c: 1}}}.{a.b.{c}}", "{a: {b: {c: 1}}}.{b: a.b.{c}}"),
        ("{a: {b: 1}}.{a.b, c: b + 1}", "{a: {b: 1}}.{b: a.b, c: b + 1}"),
        ("students.{term.name}", "students.{name: term.name}"),
        ("courses.{title, lectures.{week}}", "courses.{title, lectures: lectures.{week}}"),
        ("courses.{title, lectures.week}", "courses.{title, week: lectures.week}"),
        ("degrees.{years.modules}", "degrees.{modules: years.modules}"),
        (
            "degrees.{name, years.modules.credits}",
            "degrees.{name, credits: years.modules.credits}",
        ),
        ("group(courses, by: {lectures.week})", "group(courses, by: {week: lectures.week})"),
        ("{term.{name, weeks}.{weeks}}", "{term: term.{name, weeks}.{weeks}}"),
        ("{a: {x: 1}}.{a.{x}.x}", "{a: {x: 1}}.{x: a.{x}.x}"),
        ("{a: {b: 1}}.{(a).b}", "{a: {b: 1}}.{b: (a).b}"),
        ("courses.{lectures[week > 1].title}", "courses.{title: lectures[week > 1].title}"),
        ("students.{it.name}", "students.{name: it.name}"),
        ("courses.{title, lectures[week > 1]}", "courses.{title, lectures: lectures[week > 1]}"),
        ("{students[cohort >= 2024]}", "{students: students[cohort >= 2024]}"),
        (
            "courses.{title, lectures.(week + 1)}",
            "courses.{title, lectures: lectures.(week + 1)}",
        ),
        ("{students.(cohort)}", "{students: students.(cohort)}"),
        (
            "courses.{title, lectures | it.week}",
            "courses.{title, week: lectures | it.week}",
        ),
        ("{term | it.name}", "{name: term | it.name}"),
        ("{{x: 1}.x}", "{x: {x: 1}.x}"),
        ("{a: {b: 1}}.{(a.b)}", "{a: {b: 1}}.{b: a.b}"),
        (
            "courses.{group(lectures, by: {week}).week}",
            "courses.{week: group(lectures, by: {week}).week}",
        ),
    ],
)
def test_keyless_item_matches_named_item(
    parser: Parser, catalog: SchemaCatalog, keyless: str, named: str
) -> None:
    assert _compile(parser, catalog, keyless) == _compile(parser, catalog, named)
