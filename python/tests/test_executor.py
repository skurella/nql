from collections.abc import Callable

import pytest

from tests.util import GOOD_QUERIES, good_query_catalog

type ExecutorChecker = Callable[..., bool]


@pytest.mark.parametrize("source", GOOD_QUERIES)
def test_execute_good_query(executor_matches_snapshot: ExecutorChecker, source: str) -> None:
    assert executor_matches_snapshot(source, good_query_catalog())
