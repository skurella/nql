import pytest

from nql.catalog import SchemaCatalog
from nql.exec.executor import Executor
from nql.planner.annotator import Annotator
from nql.planner.lqp_builder import Builder
from nql.planner.lqp_format import TypeFormatter, format_lqp
from nql.planner.parser import Parser
from tests.conftest import ExecutorChecker
from tests.queries import PIPE_EQUIVALENCES, PIPE_QUERIES, PIPE_RESULT_EQUIVALENCES


@pytest.mark.parametrize("source", PIPE_QUERIES)
def test_pipe_queries(
    source: str, catalog: SchemaCatalog, executor_matches_snapshot: ExecutorChecker
) -> None:
    assert executor_matches_snapshot(source, catalog)


def _compile(parser: Parser, source: str, catalog: SchemaCatalog) -> tuple[str, str, object]:
    node = parser.parse(source)
    annotator = Annotator(catalog)
    nql_type = annotator.annotate(node)
    lqp_root = Builder(annotator).build(node)
    return (
        TypeFormatter().format(nql_type),
        format_lqp(lqp_root),
        Executor(catalog).execute(lqp_root),
    )


@pytest.mark.parametrize(("piped", "prefix"), PIPE_EQUIVALENCES)
def test_pipe_matches_prefix_form(
    piped: str, prefix: str, parser: Parser, catalog: SchemaCatalog
) -> None:
    assert _compile(parser, piped, catalog) == _compile(parser, prefix, catalog)


@pytest.mark.parametrize(("piped", "prefix"), PIPE_RESULT_EQUIVALENCES)
def test_pipe_matches_prefix_form_result(
    piped: str, prefix: str, parser: Parser, catalog: SchemaCatalog
) -> None:
    piped_type, _, piped_result = _compile(parser, piped, catalog)
    prefix_type, _, prefix_result = _compile(parser, prefix, catalog)
    assert (piped_type, piped_result) == (prefix_type, prefix_result)
