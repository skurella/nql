import pytest

from nql.catalog import SchemaCatalog
from nql.errors import ExecutionError
from nql.exec.executor import Executor
from nql.planner.annotator import Annotator
from nql.planner.lqp_builder import Builder
from nql.planner.parser import Parser
from tests.conftest import ExecutorChecker
from tests.queries import INDEX_QUERIES


@pytest.mark.parametrize("source", INDEX_QUERIES)
def test_index_queries(
    source: str, catalog: SchemaCatalog, executor_matches_snapshot: ExecutorChecker
) -> None:
    assert executor_matches_snapshot(source, catalog)


@pytest.mark.parametrize(
    ("source", "message"),
    [
        ("students[3]", "index 3 is out of range for a list of 3 elements"),
        ("students[-4]", "index -4 is out of range for a list of 3 elements"),
        ('students[name = "Ada"][1]', "index 1 is out of range for a list of 1 element"),
        ("students[false][0]", "row access into an empty list"),
        # "MSc Communications" has no years.
        ("degrees.(years[0].year)", "row access into an empty list"),
    ],
)
def test_index_out_of_range_raises(
    source: str, message: str, parser: Parser, catalog: SchemaCatalog
) -> None:
    node = parser.parse(source)
    annotator = Annotator(catalog)
    annotator.annotate(node)
    plan = Builder(annotator).build(node)
    with pytest.raises(ExecutionError, match=message):
        Executor(catalog).execute(plan)


def test_guarded_index_needs_its_own_filter_step(parser: Parser, catalog: SchemaCatalog) -> None:
    # `and` does not skip its right side, so the guard is a filter before it.
    node = parser.parse("degrees[count(years) > 0][years[0].year = 1].name")
    annotator = Annotator(catalog)
    annotator.annotate(node)
    plan = Builder(annotator).build(node)
    assert Executor(catalog).execute(plan) == [
        "MEng Electronic Engineering",
        "BEng Electrical Engineering",
    ]
