import pytest

from nql.catalog import SchemaCatalog
from tests.conftest import LqpChecker
from tests.queries import PAREN_STEP_QUERIES


@pytest.mark.parametrize("source", PAREN_STEP_QUERIES)
def test_paren_step_queries(
    source: str, catalog: SchemaCatalog, lqp_matches_snapshot: LqpChecker
) -> None:
    assert lqp_matches_snapshot(source, catalog)
