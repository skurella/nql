"""The step a dot's body starts with, and the step of a `->`, reads the source
of that dot or `->` (`Builder._dot_source`), wherever it is and whatever else
binds `it`."""

from collections.abc import Iterator
from typing import cast

import pytest

from nql.planner import ast, lqp
from nql.planner.lqp.builder import Builder
from nql.planner.parser import Parser
from nql.planner.scope import Scope
from nql.types.default_catalog import TYPE_CATALOG
from tests.catalogs import build_university_catalog


def _paths(node: object) -> Iterator[ast.Dot | ast.Each]:
    """Every `x.body` and `xs->step` in an AST, outermost first."""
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


def _own_step(path: ast.Dot | ast.Each) -> ast.Expression:
    """The step written with the dot or `->` of `path`."""
    match path:
        case ast.Dot(body=body):
            return _first_step(body)
        case ast.Each(step=step):
            return step


def _first_step(body: ast.Expression) -> ast.Expression:
    """The step a dot's `body` starts with: dots and brackets group to the
    right, so it is under the source of each inner dot and the operand of
    each bracket."""
    match body:
        case ast.Dot(source=source):
            return _first_step(source)
        case ast.Bracket(operand=operand):
            return _first_step(operand)
        case _:
            return body


@pytest.mark.parametrize(
    "query",
    [
        "courses.title",
        # Each dot's step reads its own source: `.week` reads each course's
        # lectures, not the courses.
        "courses.lectures.week",
        "(courses.lectures).week",
        "courses.lectures[week > 1].title",
        "students[cohort > 2023].name",
        # Inside a value projection `it` is the student, but the inner dot
        # binds its own source.
        "students.(courses.title)",
        "students.(s => courses.title)",
        # The source may itself be `it`.
        "courses.{t: it.title}",
        "courses.(c => c.title)",
        # Each `->` reads the whole path before it.
        "courses->lectures->week",
        "courses->[lectures->week]",
        "courses->lectures[week > 1]->title",
        "students->(s => courses->title)",
        "courses.(lectures->week)",
    ],
)
def test_a_field_step_reads_its_source(query: str) -> None:
    node = Parser().parse(query)
    builder = Builder(build_university_catalog())
    builder.build(node)
    # The paths written with a field step.
    steps = [
        (path, step)
        for path in _paths(node)
        if isinstance(step := _own_step(path), ast.FieldAccess)
    ]
    assert steps
    for path, step in steps:
        access = builder.lqp_of(step)
        assert isinstance(access, lqp.FieldAccessNode)
        assert access.producer is builder.lqp_of(path.source), (query, step.name)


def test_a_step_outside_a_dots_body() -> None:
    with pytest.raises(AssertionError, match="a step outside a dot's body"):
        Builder._dot_source(Scope.root(build_university_catalog(), TYPE_CATALOG))  # pyright: ignore[reportPrivateUsage]
