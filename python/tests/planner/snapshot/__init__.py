"""The snapshot test of the families in tests/queries.py, one module per
family: each query's snapshot shows the query, then its AST, type, plan and
result, stopping at the error that ends it. A query that starts to build or
run shows up in a snapshot diff as its error turning into a result."""

import json
import textwrap
from collections.abc import Callable
from typing import Any

import pytest

from nql.catalog import SchemaCatalog
from nql.error_format import format_error
from nql.errors import AnnotationError, ExecutionError, ParseError, UnsupportedError
from nql.planner.ast_format import format_ast
from nql.planner.lqp.builder import Builder
from nql.planner.lqp.format import TypeFormatter, format_lqp
from nql.planner.parser import Parser
from tests import queries
from tests.plan_checks import check_plan
from tests.queries import Queries
from tests.type_checked_executor import TypeCheckedExecutor, conforms

_parser = Parser()


def describe(source: str, catalog: SchemaCatalog) -> str:
    """The query and what each stage makes of it, up to the first error."""
    query = f"query: {source}" if "\n" not in source else f"query:\n{_indent(source)}"
    sections = [query]

    # Parse, then build the plan; an error ends the description.
    try:
        node = _parser.parse(source)
    except ParseError as error:
        return _ending(sections, "parse error", format_error(error, source))
    sections.append(f"ast:\n{_indent(format_ast(node))}")
    builder = Builder(catalog)
    try:
        plan = builder.build(node)
    except UnsupportedError as error:
        return _ending(sections, "unsupported", format_error(error, source))
    except AnnotationError as error:
        return _ending(sections, "annotation error", format_error(error, source))

    check_plan(source, builder, plan)

    # The type with the plan's alignment names, then the plan.
    type_formatter = TypeFormatter()
    plan_text = format_lqp(plan, type_formatter=type_formatter)
    sections.append(f"type: {type_formatter.format(plan.output_type)}")
    sections.append(f"plan:\n{_indent(plan_text)}")

    # Run the plan, checking every node's value against its type.
    try:
        result = TypeCheckedExecutor(catalog).execute(plan)
    except ExecutionError as error:
        return _ending(sections, "execution error", str(error))
    assert conforms(result, plan.output_type) is None
    return _ending(sections, "result", json.dumps(result, indent=2, sort_keys=True))


def _ending(sections: list[str], label: str, text: str) -> str:
    return "\n".join([*sections, f"{label}:\n{_indent(text)}"])


def _indent(text: str) -> str:
    return textwrap.indent(text.rstrip("\n"), "  ")


type QueryTest = Callable[[str, Any], None]

# The families that have a snapshot test, by name.
tested: set[str] = set()


def query_test(family: Queries) -> QueryTest:
    """The snapshot test of one family of tests/queries.py."""
    names = [name for name, value in vars(queries).items() if value is family]
    assert len(names) == 1, f"not one family of tests/queries.py: {names}"
    assert names[0] not in tested, f"{names[0]} has two snapshot tests"
    tested.add(names[0])

    catalog = family.catalog()

    @pytest.mark.parametrize("source", family.queries)
    def test(source: str, snapshot: Any) -> None:
        assert describe(source, catalog) == snapshot

    return test
