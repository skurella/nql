import pytest

from nql.catalog import SchemaCatalog
from nql.exec.executor import Executor
from nql.planner.annotator import Annotator
from nql.planner.lqp_builder import Builder
from nql.planner.parser import Parser
from nql.types import Alignment, FieldDef, FloatType, IntType, NqlType, StructType, TextType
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
        NqlType(
            StructType(
                fields=(
                    FieldDef("student_name", NqlType(TextType())),
                    FieldDef("grade", NqlType(IntType())),
                )
            ),
            cardinality=(Alignment(),),
        ),
        [],
    )
    node = parser.parse("group(empty_results, by: {student_name})")
    annotator = Annotator(catalog)
    annotator.annotate(node)
    lqp_root = Builder(annotator).build(node)
    assert Executor(catalog).execute(lqp_root) == []


def test_group_by_composite_keys_compare_by_value(parser: Parser) -> None:
    # Equal struct and list keys share a group whatever the stored field order;
    # lists compare in order, so [2, 1] is a different key from [1, 2].
    catalog = SchemaCatalog()
    tag_alignment = Alignment()
    catalog.register(
        "rows",
        NqlType(
            StructType(
                fields=(
                    FieldDef("id", NqlType(IntType())),
                    FieldDef(
                        "m",
                        NqlType(
                            StructType(
                                fields=(
                                    FieldDef("a", NqlType(IntType())),
                                    FieldDef("b", NqlType(FloatType())),
                                )
                            )
                        ),
                    ),
                    FieldDef("tags", NqlType(IntType(), cardinality=(tag_alignment,))),
                )
            ),
            cardinality=(Alignment(),),
        ),
        [
            {"id": 1, "m": {"a": 1, "b": 2.0}, "tags": [1, 2]},
            {"id": 2, "m": {"b": 2.0, "a": 1}, "tags": [1, 2]},
            {"id": 3, "m": {"a": 1, "b": 3.0}, "tags": [2, 1]},
        ],
    )
    node = parser.parse("group(rows, by: {m, tags}).{m, tags, ids: value.id}")
    annotator = Annotator(catalog)
    annotator.annotate(node)
    lqp_root = Builder(annotator).build(node)
    assert Executor(catalog).execute(lqp_root) == [
        {"m": {"a": 1, "b": 2.0}, "tags": [1, 2], "ids": [1, 2]},
        {"m": {"a": 1, "b": 3.0}, "tags": [2, 1], "ids": [3]},
    ]
