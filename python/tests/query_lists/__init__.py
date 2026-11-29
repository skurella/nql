"""The snapshot test of the query lists in tests/queries.py, one module per
family of lists: each query's snapshot shows the query, then its AST, type,
plan and result, or the error that ends it.

The list's name says how its queries end (tests/corpus.py); a query that ends
otherwise fails without reaching the snapshot, so updating snapshots never
turns an error into a result or back.
"""

import json
import textwrap
from collections.abc import Callable
from typing import Any

import pytest

from nql.catalog import SchemaCatalog
from nql.error_format import format_error
from nql.errors import AnnotationError, ExecutionError, UnsupportedError
from nql.planner.ast_format import format_ast
from nql.planner.lqp.builder import Builder
from nql.planner.lqp.format import TypeFormatter, format_lqp
from nql.planner.parser import Parser
from tests import queries
from tests.corpus import Ending, catalog_for, ending, query_lists
from tests.type_checked_executor import TypeCheckedExecutor, conforms


def describe(source: str, catalog: SchemaCatalog, expected: Ending) -> str:
    """The query and what each stage makes of it, up to the end it is expected to reach."""
    query = f"query: {source}" if "\n" not in source else f"query:\n{_indent(source)}"
    node = Parser().parse(source)
    sections = [query, f"ast:\n{_indent(format_ast(node))}"]

    # Build the plan, or expect the error that ends the query.
    builder = Builder(catalog)
    match expected:
        case Ending.ANNOTATION_ERROR | Ending.UNSUPPORTED:
            error_type = (
                AnnotationError if expected is Ending.ANNOTATION_ERROR else UnsupportedError
            )
            with pytest.raises(error_type) as error:
                builder.build(node)
            assert type(error.value) is error_type, f"raised {type(error.value).__name__}"
            sections.append(f"{expected.value}:\n{_indent(format_error(error.value, source))}")
            return "\n".join(sections)
        case Ending.RUNS | Ending.EXECUTION_ERROR:
            plan = builder.build(node)

    # The type with the plan's alignment names and the plan.
    type_formatter = TypeFormatter()
    plan_text = format_lqp(plan, type_formatter=type_formatter)
    sections.append(f"type: {type_formatter.format(plan.output_type)}")
    sections.append(f"plan:\n{_indent(plan_text)}")

    # Run the plan: its result, or the execution error it is expected to raise.
    executor = TypeCheckedExecutor(catalog)
    if expected is Ending.EXECUTION_ERROR:
        with pytest.raises(ExecutionError) as execution_error:
            executor.execute(plan)
        assert type(execution_error.value) is ExecutionError
        sections.append(f"{expected.value}:\n{_indent(str(execution_error.value))}")
        return "\n".join(sections)
    result = executor.execute(plan)
    assert conforms(result, plan.output_type) is None
    sections.append(f"result:\n{_indent(json.dumps(result, indent=2, sort_keys=True))}")
    return "\n".join(sections)


def _indent(text: str) -> str:
    return textwrap.indent(text.rstrip("\n"), "  ")


type QueryTest = Callable[[str, str, SchemaCatalog, SchemaCatalog, Any], None]

# The module whose test snapshots each list, by list name.
families: dict[str, str] = {}


def query_test(family: str, *lists: list[str]) -> QueryTest:
    """The snapshot test of a family's lists; `family` names its module."""
    names: list[str] = []
    for entry in lists:
        found = [name for name, value in vars(queries).items() if value is entry]
        assert len(found) == 1, f"a list of {family} is not one list of tests/queries.py: {found}"
        names += found
    for name in names:
        assert name not in families, f"{name} is in {families[name]} and {family}"
        families[name] = family

    @pytest.mark.parametrize(
        ("list_name", "source"),
        [(name, source) for name in names for source in query_lists()[name]],
    )
    def test(
        list_name: str,
        source: str,
        catalog: SchemaCatalog,
        optional_catalog: SchemaCatalog,
        snapshot: Any,
    ) -> None:
        query_catalog = catalog_for(list_name, catalog, optional_catalog)
        assert describe(source, query_catalog, ending(list_name)) == snapshot

    return test
