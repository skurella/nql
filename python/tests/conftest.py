from collections.abc import Callable
from typing import Any

import pytest

from nql.catalog import SchemaCatalog
from nql.errors import AnnotationError
from nql.planner.annotator import Annotator
from nql.planner.ast_format import format_ast
from nql.planner.lqp_builder import Builder
from nql.planner.lqp_format import format_lqp
from nql.planner.parser import Parser


@pytest.fixture(scope="session")
def parser() -> Parser:
    return Parser()


@pytest.fixture
def ast_matches_snapshot(parser: Parser, snapshot: Any) -> Callable[[str], bool]:
    def check(nql: str) -> bool:
        return format_ast(parser.parse(nql)) == snapshot

    return check


@pytest.fixture
def lqp_matches_snapshot(parser: Parser, snapshot: Any) -> Callable[..., bool]:
    def check(nql: str, catalog: SchemaCatalog | None = None) -> bool:
        if catalog is None:
            catalog = SchemaCatalog()
        node = parser.parse(nql)
        annotator = Annotator(catalog)
        annotator.annotate(node)
        return format_lqp(Builder(annotator).build(node)) == snapshot

    return check


@pytest.fixture
def annotation_error_matches_snapshot(parser: Parser, snapshot: Any) -> Callable[..., bool]:
    def check(nql: str, catalog: SchemaCatalog | None = None) -> bool:
        if catalog is None:
            catalog = SchemaCatalog()
        node = parser.parse(nql)
        with pytest.raises(AnnotationError) as exc_info:
            Annotator(catalog).annotate(node)
        return str(exc_info.value) == snapshot

    return check
