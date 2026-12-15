"""The step a dot's body starts with reads the dot's source
(`Builder._dot_source`), wherever the dot is and whatever else binds `it`."""

from collections.abc import Iterator
from typing import cast

import pytest

from nql.planner import ast, lqp
from nql.planner.lqp.builder import Builder
from nql.planner.parser import Parser
from nql.planner.scope import Scope
from nql.types.default_catalog import TYPE_CATALOG
from tests.catalogs import build_university_catalog


def _dots(node: object) -> Iterator[ast.Dot]:
    """Every dot in an AST, outermost first."""
    if isinstance(node, ast.Dot):
        yield node
    if isinstance(node, ast.Node):
        values: list[object] = list(vars(node).values())
        for value in values:
            children: list[object] = (
                list(cast(list[object], value)) if isinstance(value, list) else [value]
            )
            for child in children:
                yield from _dots(child)


def _own_step(body: ast.Expression) -> ast.Expression:
    """The step written with the dot whose body is `body`: dots and brackets
    group to the right, so it is under the source of each inner dot and the
    operand of each bracket."""
    match body:
        case ast.Dot(source=source):
            return _own_step(source)
        case ast.Bracket(operand=operand):
            return _own_step(operand)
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
    ],
)
def test_a_dots_field_access_reads_its_source(query: str) -> None:
    node = Parser().parse(query)
    builder = Builder(build_university_catalog())
    builder.build(node)
    # The dots written with a field access.
    steps = [
        (dot, step)
        for dot in _dots(node)
        if isinstance(step := _own_step(dot.body), ast.FieldAccess)
    ]
    assert steps
    for dot, step in steps:
        access = builder.lqp_of(step)
        assert isinstance(access, lqp.FieldAccessNode)
        assert access.producer is builder.lqp_of(dot.source), (query, step.name)


def test_a_step_outside_a_dots_body() -> None:
    with pytest.raises(AssertionError, match="a step outside a dot's body"):
        Builder._dot_source(Scope.root(build_university_catalog(), TYPE_CATALOG))  # pyright: ignore[reportPrivateUsage]
