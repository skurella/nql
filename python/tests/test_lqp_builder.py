from collections.abc import Callable

import pytest

from tests.util import GOOD_QUERIES, good_query_catalog

type LqpChecker = Callable[..., bool]


@pytest.mark.parametrize("source", GOOD_QUERIES)
def test_good_query_lqp(lqp_matches_snapshot: LqpChecker, source: str) -> None:
    assert lqp_matches_snapshot(source, good_query_catalog())
