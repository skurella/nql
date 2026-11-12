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


# A keyless path item means the same as its `name: path` spelling.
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
    ],
)
def test_keyless_item_matches_named_item(
    parser: Parser, catalog: SchemaCatalog, keyless: str, named: str
) -> None:
    assert _compile(parser, catalog, keyless) == _compile(parser, catalog, named)
