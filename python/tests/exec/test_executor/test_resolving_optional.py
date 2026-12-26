import pytest

from nql.planner.parser import Parser
from tests.conftest import assert_equivalent
from tests.queries import RESOLVING_OPTIONAL_EQUIVALENCES


@pytest.mark.parametrize(("on_list", "per_element"), RESOLVING_OPTIONAL_EQUIVALENCES.pairs)
def test_resolving_a_list_matches_resolving_each_element(
    on_list: str, per_element: str, parser: Parser
) -> None:
    assert_equivalent(RESOLVING_OPTIONAL_EQUIVALENCES, on_list, per_element, parser)
