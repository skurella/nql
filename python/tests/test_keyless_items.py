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
        ("{term.{name, weeks}}", "{term: term.{name, weeks}}"),
        ("{term.{name}, n: term.name}", "{term: term.{name}, n: term.name}"),
        ("{term.{name, weeks}.{weeks}}", "{term: term.{name, weeks}.{weeks}}"),
        ("{a: {x: 1, y: 2}}.{a.{x, y}}", "{a: {x: 1, y: 2}}.{a: a.{x, y}}"),
        ("{a: {b: 1}}.{a.{b}, c: a.b + 1}", "{a: {b: 1}}.{a: a.{b}, c: a.b + 1}"),
        ("students.{term.{name}}", "students.{term: term.{name}}"),
        ("{a: {x: 1}}.{(a).{x}}", "{a: {x: 1}}.{a: a.{x}}"),
        ("courses.{title, lectures.{week}}", "courses.{title, lectures: lectures.{week}}"),
        (
            "degrees.{name, years.{modules.{credits}}}",
            "degrees.{name, years: years.{modules: modules.{credits}}}",
        ),
        ("courses.{title, lectures[week > 1]}", "courses.{title, lectures: lectures[week > 1]}"),
        ("{students[cohort >= 2024]}", "{students: students[cohort >= 2024]}"),
        (
            "courses.{title, lectures.(week + 1)}",
            "courses.{title, lectures: lectures.(week + 1)}",
        ),
        ("{students.(cohort)}", "{students: students.(cohort)}"),
        ("{term | it.{weeks}}", "{term: term | it.{weeks}}"),
        ("{students | count(it)}", "{students: students | count(it)}"),
        ("{students | term.{weeks}}", "{students: students | term.{weeks}}"),
        (
            "courses.{title, lectures | it[week > 1]}",
            "courses.{title, lectures: lectures | it[week > 1]}",
        ),
    ],
)
def test_keyless_item_matches_named_item(
    parser: Parser, catalog: SchemaCatalog, keyless: str, named: str
) -> None:
    assert _compile(parser, catalog, keyless) == _compile(parser, catalog, named)
