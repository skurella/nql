from collections.abc import Callable
from typing import Any

import pytest

from nql.planner.annotator import Annotator
from nql.planner.lqp_builder import Builder
from nql.planner.lqp_format import format_lqp
from nql.planner.parser import Parser


@pytest.fixture(scope="session")
def parser() -> Parser:
    return Parser()


@pytest.fixture
def lqp_matches_snapshot(parser: Parser, snapshot: Any) -> Callable[[str], bool]:
    def check(nql: str) -> bool:
        node = parser.parse(nql)
        annotator = Annotator()
        annotator.visit(node, [])
        return format_lqp(Builder(annotator).build(node)) == snapshot

    return check
