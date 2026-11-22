import pytest

from nql.catalog import SchemaCatalog
from tests.conftest import LqpChecker
from tests.queries import VALUE_CONSTRUCTION_QUERIES


@pytest.mark.parametrize("source", VALUE_CONSTRUCTION_QUERIES)
def test_value_construction_queries(
    source: str, catalog: SchemaCatalog, lqp_matches_snapshot: LqpChecker
) -> None:
    assert lqp_matches_snapshot(source, catalog)
