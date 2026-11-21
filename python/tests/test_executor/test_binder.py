import pytest

from nql.catalog import SchemaCatalog
from nql.planner.parser import Parser
from tests.conftest import ExecutorChecker, compile_query
from tests.queries import BINDER_EQUIVALENCES, BINDER_QUERIES


@pytest.mark.parametrize("source", BINDER_QUERIES)
def test_binder_queries(
    source: str, catalog: SchemaCatalog, executor_matches_snapshot: ExecutorChecker
) -> None:
    assert executor_matches_snapshot(source, catalog)


@pytest.mark.parametrize(("binder", "it"), BINDER_EQUIVALENCES)
def test_binder_matches_it_form(
    binder: str, it: str, parser: Parser, catalog: SchemaCatalog
) -> None:
    assert compile_query(parser, binder, catalog) == compile_query(parser, it, catalog)
