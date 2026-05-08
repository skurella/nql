import pytest

from nql.catalog import SchemaCatalog
from tests.conftest import LqpChecker
from tests.queries import GROUP_BY_QUERIES


@pytest.mark.parametrize("source", GROUP_BY_QUERIES)
def test_group_by_queries(
    source: str, catalog: SchemaCatalog, lqp_matches_snapshot: LqpChecker
) -> None:
    assert lqp_matches_snapshot(source, catalog)
