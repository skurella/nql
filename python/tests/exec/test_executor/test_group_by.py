import pytest

from nql.catalog import SchemaCatalog
from nql.exec.executor import Executor
from nql.planner.lqp.builder import Builder
from nql.planner.parser import Parser
from nql.types import FieldDef, FloatType, IntType, NqlType, StructType, TextType
from nql.types.cardinality import Axis
from tests.catalog import table_alignment
from tests.conftest import ExecutorChecker, compile_query
from tests.queries import (
    GROUP_BY_QUERIES,
    GROUP_INTO_EQUIVALENCES,
    GROUP_INTO_RESULT_EQUIVALENCES,
)


@pytest.mark.parametrize("source", GROUP_BY_QUERIES)
def test_group_by_queries(
    source: str, catalog: SchemaCatalog, executor_matches_snapshot: ExecutorChecker
) -> None:
    assert executor_matches_snapshot(source, catalog)


@pytest.mark.parametrize(("into", "projection"), GROUP_INTO_EQUIVALENCES)
def test_group_into_matches_projection_form(
    into: str, projection: str, parser: Parser, catalog: SchemaCatalog
) -> None:
    into_type, _, into_result = compile_query(parser, into, catalog)
    projection_type, _, projection_result = compile_query(parser, projection, catalog)
    assert (into_type, into_result) == (projection_type, projection_result)


@pytest.mark.parametrize(("written", "left_out"), GROUP_INTO_RESULT_EQUIVALENCES)
def test_group_into_default_matches_left_out(
    written: str, left_out: str, parser: Parser, catalog: SchemaCatalog
) -> None:
    written_type, _, written_result = compile_query(parser, written, catalog)
    left_out_type, _, left_out_result = compile_query(parser, left_out, catalog)
    assert (written_type, written_result) == (left_out_type, left_out_result)


@pytest.mark.parametrize(
    "source",
    [
        "group(empty_results, by: {student_name})",
        "group(empty_results, by: {student_name}, into: {n: count(it)})",
    ],
)
def test_group_by_empty_input_executes(source: str, parser: Parser) -> None:
    catalog = SchemaCatalog()
    catalog.register(
        "empty_results",
        NqlType(
            StructType(
                fields=(
                    FieldDef("student_name", NqlType(TextType(), optional=False)),
                    FieldDef("grade", NqlType(IntType(), optional=False)),
                )
            ),
            cardinality=(Axis(table_alignment(), optional=False),),
            optional=False,
        ),
        [],
    )
    node = parser.parse(source)
    lqp_root = Builder(catalog).build(node)
    assert Executor(catalog).execute(lqp_root) == []


def test_group_by_composite_keys_compare_by_value(parser: Parser) -> None:
    # Equal struct and list keys share a group whatever the stored field order;
    # lists compare in order, so [2, 1] is a different key from [1, 2].
    catalog = SchemaCatalog()
    tag_alignment = table_alignment()
    catalog.register(
        "rows",
        NqlType(
            StructType(
                fields=(
                    FieldDef("id", NqlType(IntType(), optional=False)),
                    FieldDef(
                        "m",
                        NqlType(
                            StructType(
                                fields=(
                                    FieldDef("a", NqlType(IntType(), optional=False)),
                                    FieldDef("b", NqlType(FloatType(), optional=False)),
                                )
                            ),
                            optional=False,
                        ),
                    ),
                    FieldDef(
                        "tags",
                        NqlType(
                            IntType(),
                            cardinality=(Axis(tag_alignment, optional=False),),
                            optional=False,
                        ),
                    ),
                )
            ),
            cardinality=(Axis(table_alignment(), optional=False),),
            optional=False,
        ),
        [
            {"id": 1, "m": {"a": 1, "b": 2.0}, "tags": [1, 2]},
            {"id": 2, "m": {"b": 2.0, "a": 1}, "tags": [1, 2]},
            {"id": 3, "m": {"a": 1, "b": 3.0}, "tags": [2, 1]},
        ],
    )
    node = parser.parse("group(rows, by: {m, tags}).{m, tags, ids: value.id}")
    lqp_root = Builder(catalog).build(node)
    assert Executor(catalog).execute(lqp_root) == [
        {"m": {"a": 1, "b": 2.0}, "tags": [1, 2], "ids": [1, 2]},
        {"m": {"a": 1, "b": 3.0}, "tags": [2, 1], "ids": [3]},
    ]
