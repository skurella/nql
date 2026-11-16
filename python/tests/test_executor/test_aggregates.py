import pytest

from nql.catalog import SchemaCatalog
from nql.errors import ExecutionError
from nql.exec.executor import Executor
from nql.planner.annotator import Annotator
from nql.planner.lqp_builder import Builder
from nql.planner.parser import Parser
from tests.conftest import ExecutorChecker
from tests.queries import AGGREGATE_QUERIES


@pytest.mark.parametrize("source", AGGREGATE_QUERIES)
def test_aggregate_queries(
    source: str, catalog: SchemaCatalog, executor_matches_snapshot: ExecutorChecker
) -> None:
    assert executor_matches_snapshot(source, catalog)


@pytest.mark.parametrize("op", ["min", "max", "avg"])
@pytest.mark.parametrize(
    "template",
    [
        "{op}(students[false].cohort)",
        # Nested empty: "MSc Communications" has no years, so no module credits.
        "degrees.{{x: {op}(years.modules.credits)}}",
    ],
)
def test_aggregate_on_empty_raises(
    op: str, template: str, parser: Parser, catalog: SchemaCatalog
) -> None:
    node = parser.parse(template.format(op=op))
    annotator = Annotator(catalog)
    annotator.annotate(node)
    plan = Builder(annotator).build(node)
    with pytest.raises(ExecutionError, match="empty"):
        Executor(catalog).execute(plan)
