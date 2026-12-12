import pytest

from nql.planner.parser import Parser
from tests.conftest import assert_equivalent
from tests.queries import PIPE_EQUIVALENCES, PIPE_RESULT_EQUIVALENCES


@pytest.mark.parametrize(("piped", "prefix"), PIPE_EQUIVALENCES.pairs)
def test_pipe_matches_prefix_form(piped: str, prefix: str, parser: Parser) -> None:
    assert_equivalent(PIPE_EQUIVALENCES, piped, prefix, parser)


@pytest.mark.parametrize(("piped", "prefix"), PIPE_RESULT_EQUIVALENCES.pairs)
def test_pipe_matches_prefix_form_result(piped: str, prefix: str, parser: Parser) -> None:
    assert_equivalent(PIPE_RESULT_EQUIVALENCES, piped, prefix, parser)
