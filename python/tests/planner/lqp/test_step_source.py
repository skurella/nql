"""A field step reads the source of the `.` or `->` it is written with,
wherever the path is and whatever else binds `it`."""

from collections.abc import Iterator
from typing import cast

import pytest

from nql.planner import ast, lqp
from nql.planner.lqp.builder import Builder
from nql.planner.parser import Parser
from tests.catalogs import build_university_catalog


def _paths(node: object) -> Iterator[ast.Dot | ast.Each]:
    """Every `x.step` and `xs->step` in an AST, outermost first."""
    if isinstance(node, ast.Dot | ast.Each):
        yield node
    if isinstance(node, ast.Node):
        values: list[object] = list(vars(node).values())
        for value in values:
            children: list[object] = (
                list(cast(list[object], value)) if isinstance(value, list) else [value]
            )
            for child in children:
                yield from _paths(child)


@pytest.mark.parametrize(
    "query",
    [
        "term.name",
        "courses->title",
        # Each step reads its own source: `->week` reads the joined lectures,
        # not the courses.
        "courses->lectures->week",
        "courses->[lectures->week]",
        "courses->lectures[week > 1]->title",
        "students[cohort > 2023]->name",
        # Inside a value projection `it` is the student, but the inner path
        # reads its own source.
        "students->(courses->title)",
        "students->(s => courses->title)",
        # The source may itself be `it`.
        "courses->{t: it.title}",
        "courses->(c => c.title)",
    ],
)
def test_a_field_step_reads_its_source(query: str) -> None:
    node = Parser().parse(query)
    builder = Builder(build_university_catalog())
    builder.build(node)
    # The paths written with a field step.
    paths = [path for path in _paths(node) if isinstance(path.step, ast.FieldAccess)]
    assert paths
    for path in paths:
        access = builder.lqp_of(path.step)
        assert isinstance(access, lqp.FieldAccessNode)
        assert access.producer is builder.lqp_of(path.source), (query, access.field_name)
