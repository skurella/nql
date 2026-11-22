import pytest

from nql.catalog import SchemaCatalog
from tests.conftest import LqpChecker
from tests.queries import PIPE_QUERIES


@pytest.mark.parametrize("source", PIPE_QUERIES)
def test_pipe_queries(
    source: str, catalog: SchemaCatalog, lqp_matches_snapshot: LqpChecker
) -> None:
    assert lqp_matches_snapshot(source, catalog)
