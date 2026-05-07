import pytest

from nql.catalog import SchemaCatalog
from tests.conftest import LqpChecker
from tests.queries import SCALAR_EXPRESSION_QUERIES


@pytest.mark.parametrize("source", SCALAR_EXPRESSION_QUERIES)
def test_scalar_expression_queries(
    source: str, catalog: SchemaCatalog, lqp_matches_snapshot: LqpChecker
) -> None:
    assert lqp_matches_snapshot(source, catalog)
