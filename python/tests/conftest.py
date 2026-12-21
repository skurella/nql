from collections.abc import Callable
from typing import Any

import pytest

from nql.catalog import SchemaCatalog
from nql.error_format import format_error
from nql.errors import AnnotationError, ParseError
from nql.planner.ast_format import format_ast
from nql.planner.lqp.builder import Builder
from nql.planner.lqp.format import TypeFormatter, format_lqp
from nql.planner.parser import Parser
from tests.catalogs import (
    CatalogAlignments,
    build_optional_catalog,
    build_university_catalog,
    university_alignments,
)
from tests.plan_checks import check_plan
from tests.queries import EquivalenceKind, Equivalences
from tests.type_checked_executor import TypeCheckedExecutor

type AstChecker = Callable[[str], bool]
type AnnotationChecker = Callable[[str, SchemaCatalog], bool]
type ParseErrorChecker = Callable[[str], bool]
type AnnotationErrorChecker = Callable[[str, SchemaCatalog], bool]


def pytest_make_parametrize_id(config: pytest.Config, val: object, argname: str) -> str | None:
    """Name a test by a string parameter's whole text, so snapshot names show a query however long.

    pytest replaces a string parameter over 100 characters with `argname` plus its index;
    this escapes the text as pytest does for a shorter one. A cast's `::` is written `: :`,
    since pytest and syrupy read `::` in a test's name as a separator.
    """
    if not isinstance(val, str):
        return None
    has_cast = "::" in val
    if has_cast or len(val) > 100:
        return val.replace("::", ": :").encode("unicode_escape").decode("ascii")
    return None


def compile_query(parser: Parser, source: str, catalog: SchemaCatalog) -> tuple[str, str, object]:
    """The query's type, text plan and result, for comparing two queries;
    its plan must pass the checks every plan passes."""
    node = parser.parse(source)
    builder = Builder(catalog)
    lqp_root = builder.build(node)
    check_plan(source, builder, lqp_root)
    nql_type = lqp_root.output_type
    return (
        TypeFormatter().format(nql_type),
        format_lqp(lqp_root),
        TypeCheckedExecutor(catalog).execute(lqp_root),
    )


def assert_equivalent(equivalences: Equivalences, first: str, second: str, parser: Parser) -> None:
    """The two queries, on the catalog of `equivalences`, share what its kind says."""
    catalog = equivalences.catalog.build()
    first_compiled = compile_query(parser, first, catalog)
    second_compiled = compile_query(parser, second, catalog)
    match equivalences.kind:
        case EquivalenceKind.TYPE_PLAN_AND_RESULT:
            assert first_compiled == second_compiled
        case EquivalenceKind.TYPE_AND_RESULT:
            first_type, _, first_result = first_compiled
            second_type, _, second_result = second_compiled
            assert (first_type, first_result) == (second_type, second_result)


@pytest.fixture(scope="session")
def parser() -> Parser:
    return Parser()


@pytest.fixture(scope="session")
def catalog_alignments() -> CatalogAlignments:
    return university_alignments()


@pytest.fixture(scope="session")
def catalog() -> SchemaCatalog:
    return build_university_catalog()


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
    return build_optional_catalog()
