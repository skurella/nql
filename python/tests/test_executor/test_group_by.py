import pytest

from nql.catalog import SchemaCatalog
from nql.exec.executor import Executor
from nql.planner.annotator import Annotator
from nql.planner.lqp_builder import Builder
from nql.planner.parser import Parser
from nql.types import Alignment, FieldDef, IntType, StructType, TextType
from tests.conftest import ExecutorChecker
from tests.queries import GROUP_BY_QUERIES


@pytest.mark.parametrize("source", GROUP_BY_QUERIES)
def test_group_by_queries(
    source: str, catalog: SchemaCatalog, executor_matches_snapshot: ExecutorChecker
) -> None:
    assert executor_matches_snapshot(source, catalog)


def test_group_by_empty_input_executes(parser: Parser) -> None:
    catalog = SchemaCatalog()
    catalog.register(
        "empty_results",
        StructType(
            fields=(FieldDef("student_name", TextType()), FieldDef("grade", IntType())),
            cardinality=(Alignment(),),
        ),
        [],
    )
    node = parser.parse("group(empty_results, by: {student_name})")
    annotator = Annotator(catalog)
    annotator.annotate(node)
    lqp_root = Builder(annotator).build(node)
    assert Executor(catalog).execute(lqp_root) == []
