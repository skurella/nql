import pytest

from nql.catalog import SchemaCatalog
from nql.planner.parser import Parser
from tests.conftest import compile_query
from tests.queries import PIPE_EQUIVALENCES, PIPE_RESULT_EQUIVALENCES


@pytest.mark.parametrize(("piped", "prefix"), PIPE_EQUIVALENCES)
def test_pipe_matches_prefix_form(
    piped: str, prefix: str, parser: Parser, catalog: SchemaCatalog
) -> None:
    assert compile_query(parser, piped, catalog) == compile_query(parser, prefix, catalog)


@pytest.mark.parametrize(("piped", "prefix"), PIPE_RESULT_EQUIVALENCES)
def test_pipe_matches_prefix_form_result(
    piped: str, prefix: str, parser: Parser, catalog: SchemaCatalog
) -> None:
    piped_type, _, piped_result = compile_query(parser, piped, catalog)
    prefix_type, _, prefix_result = compile_query(parser, prefix, catalog)
    assert (piped_type, piped_result) == (prefix_type, prefix_result)
