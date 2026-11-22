import json
from collections.abc import Callable
from typing import Any

import pytest

from nql.catalog import SchemaCatalog
from nql.error_format import format_error
from nql.errors import AnnotationError, ParseError
from nql.exec.executor import Executor
from nql.planner.ast_format import format_ast
from nql.planner.lqp.builder import Builder
from nql.planner.lqp.format import TypeFormatter, format_lqp
from nql.planner.parser import Parser
from tests.catalog import CatalogAlignments, build_catalog_alignments, build_test_catalog

type AstChecker = Callable[[str], bool]
type AnnotationChecker = Callable[[str, SchemaCatalog], bool]
type LqpChecker = Callable[[str, SchemaCatalog], bool]
type ExecutorChecker = Callable[[str, SchemaCatalog], bool]
type ParseErrorChecker = Callable[[str], bool]
type AnnotationErrorChecker = Callable[[str, SchemaCatalog], bool]


def pytest_make_parametrize_id(config: pytest.Config, val: object, argname: str) -> str | None:
    """Name a test by a string parameter's whole text, so snapshot names show a query however long.

    pytest replaces a string parameter over 100 characters with `argname` plus its index;
    this escapes the text as pytest does for a shorter one.
    """
    if isinstance(val, str) and len(val) > 100:
        return val.encode("unicode_escape").decode("ascii")
    return None


def compile_query(parser: Parser, source: str, catalog: SchemaCatalog) -> tuple[str, str, object]:
    """The query's type, text plan and result, for comparing two queries."""
    node = parser.parse(source)
    lqp_root = Builder(catalog).build(node)
    nql_type = lqp_root.output_type
    return (
        TypeFormatter().format(nql_type),
        format_lqp(lqp_root),
        Executor(catalog).execute(lqp_root),
    )


@pytest.fixture(scope="session")
def parser() -> Parser:
    return Parser()


@pytest.fixture(scope="session")
def catalog_alignments() -> CatalogAlignments:
    return build_catalog_alignments()


@pytest.fixture(scope="session")
def catalog(catalog_alignments: CatalogAlignments) -> SchemaCatalog:
    return build_test_catalog(catalog_alignments)


@pytest.fixture
def ast_matches_snapshot(parser: Parser, snapshot: Any) -> AstChecker:
    def check(nql: str) -> bool:
        return format_ast(parser.parse(nql)) == snapshot

    return check


@pytest.fixture
def annotation_matches_snapshot(parser: Parser, snapshot: Any) -> AnnotationChecker:
    def check(nql: str, catalog: SchemaCatalog) -> bool:
        node = parser.parse(nql)
        nql_type = Builder(catalog).build(node).output_type
        return TypeFormatter().format(nql_type) == snapshot

    return check


@pytest.fixture
def lqp_matches_snapshot(parser: Parser, snapshot: Any) -> LqpChecker:
    def check(nql: str, catalog: SchemaCatalog) -> bool:
        node = parser.parse(nql)
        builder = Builder(catalog)
        lqp_root = builder.build(node)
        return format_lqp(lqp_root) == snapshot

    return check


@pytest.fixture
def executor_matches_snapshot(parser: Parser, snapshot: Any) -> ExecutorChecker:
    def check(nql: str, catalog: SchemaCatalog) -> bool:
        node = parser.parse(nql)
        builder = Builder(catalog)
        lqp_root = builder.build(node)
        executor = Executor(catalog)
        result = executor.execute(lqp_root)
        return json.dumps(result, indent=2, sort_keys=True) == snapshot

    return check


@pytest.fixture
def parse_error_matches_snapshot(parser: Parser, snapshot: Any) -> ParseErrorChecker:
    def check(nql: str) -> bool:
        with pytest.raises(ParseError) as exc_info:
            parser.parse(nql)
        return format_error(exc_info.value, nql) == snapshot

    return check


@pytest.fixture
def annotation_error_matches_snapshot(parser: Parser, snapshot: Any) -> AnnotationErrorChecker:
    def check(nql: str, catalog: SchemaCatalog) -> bool:
        node = parser.parse(nql)
        with pytest.raises(AnnotationError) as exc_info:
            Builder(catalog).build(node)
        return format_error(exc_info.value, nql) == snapshot

    return check


@pytest.fixture(scope="session")
def optional_catalog() -> SchemaCatalog:
    """A catalog with optional values and nulls (tests/optional_catalog.py)."""
    from tests.optional_catalog import build_optional_catalog

    return build_optional_catalog()
