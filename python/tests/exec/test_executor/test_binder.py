import pytest

from nql.planner.parser import Parser
from tests.conftest import assert_equivalent
from tests.queries import BINDER_EQUIVALENCES


@pytest.mark.parametrize(("binder", "it"), BINDER_EQUIVALENCES.pairs)
def test_binder_matches_it_form(binder: str, it: str, parser: Parser) -> None:
    assert_equivalent(BINDER_EQUIVALENCES, binder, it, parser)
