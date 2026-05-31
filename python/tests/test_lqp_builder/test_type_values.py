import pytest

from nql.catalog import SchemaCatalog
from tests.conftest import LqpChecker
from tests.queries import TYPE_VALUE_QUERIES


@pytest.mark.parametrize("source", TYPE_VALUE_QUERIES)
def test_type_value_queries(
    source: str, catalog: SchemaCatalog, lqp_matches_snapshot: LqpChecker
) -> None:
    assert lqp_matches_snapshot(source, catalog)
