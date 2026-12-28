import pytest

from nql.planner.parser import Parser
from tests.conftest import assert_equivalent
from tests.queries import FLAT_PATH_EQUIVALENCES


@pytest.mark.parametrize(("first", "second"), FLAT_PATH_EQUIVALENCES.pairs)
def test_flat_paths_that_mean_the_same(first: str, second: str, parser: Parser) -> None:
    assert_equivalent(FLAT_PATH_EQUIVALENCES, first, second, parser)
