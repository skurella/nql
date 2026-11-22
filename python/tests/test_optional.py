"""Optional values (`T?`, docs/types.md): typing and results over a catalog
with nulls. Every node's value is checked against its type."""

import json

import pytest

from nql.catalog import SchemaCatalog
from nql.errors import AnnotationError, ExecutionError
from nql.planner.lqp.builder import Builder
from nql.planner.lqp.format import TypeFormatter
from nql.planner.parser import Parser
from tests.checked_executor import CheckedExecutor
from tests.optional_catalog import build_optional_catalog


@pytest.fixture(scope="module")
def optional_catalog() -> SchemaCatalog:
    return build_optional_catalog()


# (query, type, result as JSON)
TYPED = [
    # Scalar operators carry null, per element.
    ("mark + 1", "int?", "null"),
    ("five + 1", "int?", "6"),
    ("price * 2", "float?", "19.0"),
    ("five > 0", "bool?", "true"),
    ("flag = flag", "bool?", "null"),
    ("false and flag", "bool?", "null"),
    ("true or flag", "bool?", "null"),
    ("not flag", "bool?", "null"),
    ("-mark", "int?", "null"),
    ("marks + 1", "int? @ (A,)", "[7, null, 9]"),
    ("mark + xs", "int? @ (A,)", "[null, null, null]"),
    ("five + xs", "int? @ (A,)", "[6, 7, 8]"),
    ("ys + 1", "int @ (A,)?", "null"),
    ("zs + 1", "int @ (A,)?", "[2, 3]"),
    ("mark + zs", "int? @ (A,)?", "[null, null]"),
    ("xs.(mark)", "int? @ (A,)", "[null, null, null]"),
    # Field access skips null.
    ("customer.address.city", "text?", "null"),
    ("rows.f", "int? @ (A,)", "[5, null, -1]"),
    ("transcripts.marks", "int? @ (A?, B)", "[null, [], [null, 8]]"),
    ("people.address.city", "text? @ (A,)", '["London", null, "Paris"]'),
    ("people.scores", "int @ (A?, B)", "[[3, 4], null, []]"),
    # On a list that is not optional, a step binds each element as it is.
    ("rows.(f)", "int? @ (A,)", "[5, null, -1]"),
    ("rows.(1)", "int @ (A,)", "[1, 1, 1]"),
    ("rows.{*}", "{f: int?} @ (A,)", '[{"f": 5}, {"f": null}, {"f": -1}]'),
    (
        "people.{name, n: age + 1}",
        "{name: text, n: int?} @ (A,)",
        '[{"n": 37, "name": "Ada"}, {"n": null, "name": "Bo"}, {"n": 21, "name": "Cy"}]',
    ),
    ("people.(scores.(it + age))", "int? @ (A?, B)", "[[39, 40], null, []]"),
    ("nested.(it)", "int @ (A?, B)", "[[1, 2], null, []]"),
    # The pipe binds the whole value, null included.
    ("mark | it + 1", "int?", "null"),
]


@pytest.mark.parametrize(("source", "expected_type", "expected"), TYPED)
def test_optional_typed(
    source: str, expected_type: str, expected: str, optional_catalog: SchemaCatalog
) -> None:
    plan = Builder(optional_catalog).build(Parser().parse(source))
    assert TypeFormatter().format(plan.output_type) == expected_type
    result = CheckedExecutor(optional_catalog).execute(plan)
    assert json.dumps(result, sort_keys=True) == json.dumps(json.loads(expected), sort_keys=True)


# (query, part of the annotation error)
ANNOTATION_ERRORS: list[tuple[str, str]] = [
    ("xs + marks", "between two lists"),
]


@pytest.mark.parametrize(("source", "message"), ANNOTATION_ERRORS)
def test_optional_annotation_errors(
    source: str, message: str, optional_catalog: SchemaCatalog
) -> None:
    with pytest.raises(AnnotationError, match=message):
        Builder(optional_catalog).build(Parser().parse(source))


# (query, part of the execution error)
EXECUTION_ERRORS: list[tuple[str, str]] = []


@pytest.mark.parametrize(("source", "message"), EXECUTION_ERRORS)
def test_optional_execution_errors(
    source: str, message: str, optional_catalog: SchemaCatalog
) -> None:
    plan = Builder(optional_catalog).build(Parser().parse(source))
    with pytest.raises(ExecutionError, match=message):
        CheckedExecutor(optional_catalog).execute(plan)
