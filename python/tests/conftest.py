import json
from collections.abc import Callable
from typing import Any

import pytest

from nql.catalog import SchemaCatalog
from nql.errors import AnnotationError
from nql.exec.executor import Executor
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
        builder = Builder(annotator)
        lqp_root = builder.build(node)
        formatted = format_lqp(lqp_root)
        return formatted == snapshot

    return check


@pytest.fixture
def executor_matches_snapshot(parser: Parser, snapshot: Any) -> Callable[..., bool]:
    def check(nql: str, catalog: SchemaCatalog | None = None) -> bool:
        if catalog is None:
            catalog = SchemaCatalog()
        node = parser.parse(nql)
        annotator = Annotator(catalog)
        annotator.annotate(node)
        builder = Builder(annotator)
        lqp_root = builder.build(node)
        executor = Executor(catalog)
        result = executor.execute(lqp_root)
        serialized = json.dumps(result, indent=2, sort_keys=True)
        return serialized == snapshot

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
