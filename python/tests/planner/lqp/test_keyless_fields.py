import json

import pytest

from nql.catalog import SchemaCatalog
from nql.exec.executor import Executor
from nql.planner.lqp.builder import Builder
from nql.planner.lqp.format import TypeFormatter, format_lqp
from nql.planner.parser import Parser
from nql.values import to_json_value


def _compile(parser: Parser, catalog: SchemaCatalog, source: str) -> tuple[str, str, str]:
    node = parser.parse(source)
    lqp_root = Builder(catalog).build(node)
    nql_type = lqp_root.output_type
    result = Executor(catalog).execute(lqp_root)
    return (
        TypeFormatter().format(nql_type),
        format_lqp(lqp_root),
        json.dumps(to_json_value(result), indent=2, sort_keys=True),
    )


# A keyless field means the same as its explicitly named spelling.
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
        (
            "courses->{title, lectures->{week}}",
            "courses->{title, lectures: lectures->{week}}",
        ),
        ("courses.{title, lectures[week > 1]}", "courses.{title, lectures: lectures[week > 1]}"),
        ("{students[cohort >= 2024]}", "{students: students[cohort >= 2024]}"),
        (
            "courses.{title, lectures[week > 1].{title}}",
            "courses.{title, lectures: lectures[week > 1].{title}}",
        ),
    ],
)
def test_keyless_field_matches_named_field(
    parser: Parser, catalog: SchemaCatalog, keyless: str, named: str
) -> None:
    assert _compile(parser, catalog, keyless) == _compile(parser, catalog, named)


# `x!` keeps the name of `x`.
@pytest.mark.parametrize(
    ("keyless", "named"),
    [
        ("{five!}", "{five: five!}"),
        ("{r5!.{f}}", "{r5: r5!.{f}}"),
        ("xs.{x: it, five!}", "xs.{x: it, five: five!}"),
    ],
)
def test_keyless_assert_present_matches_named_field(
    parser: Parser, optional_catalog: SchemaCatalog, keyless: str, named: str
) -> None:
    assert _compile(parser, optional_catalog, keyless) == _compile(parser, optional_catalog, named)
