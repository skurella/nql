"""Optional values (`T?`, docs/types.md): typing and results over a catalog
with nulls. Every node's value is checked against its type."""

import json

import pytest

from nql.catalog import SchemaCatalog
from nql.errors import AnnotationError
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
    # `and` and `or` follow three-valued logic.
    ("false and flag", "bool?", "false"),
    ("flag and false", "bool?", "false"),
    ("true or flag", "bool?", "true"),
    ("flag or true", "bool?", "true"),
    ("true and flag", "bool?", "null"),
    ("false or flag", "bool?", "null"),
    ("flag or xs.(it > 1)", "bool? @ (A,)", "[null, true, true]"),
    ("not flag", "bool?", "null"),
    ("-mark", "int?", "null"),
    ("marks + 1", "int? @ (A,)", "[7, null, 9]"),
    ("-marks", "int? @ (A,)", "[-6, null, -8]"),
    ("empty_zs + 1", "int @ (A?,)", "[]"),
    ("xs.(zs)", "int @ (A, B?)", "[[1, 2], [1, 2], [1, 2]]"),
    ("mark + xs", "int? @ (A,)", "[null, null, null]"),
    ("five + xs", "int? @ (A,)", "[6, 7, 8]"),
    ("ys + 1", "int @ (A?,)", "null"),
    ("zs + 1", "int @ (A?,)", "[2, 3]"),
    ("mark + zs", "int? @ (A?,)", "[null, null]"),
    ("xs.(mark)", "int? @ (A,)", "[null, null, null]"),
    # Field access skips null.
    ("customer.address.city", "text?", "null"),
    ("r5.f", "int?", "5"),
    ("s_null.g", "int?", "null"),
    ("transcript.marks", "int? @ (A?,)", "null"),
    ("rows.f", "int? @ (A,)", "[5, null, -1]"),
    ("transcripts.marks", "int? @ (A, B?)", "[null, [], [null, 8]]"),
    ("people.address.city", "text? @ (A,)", '["London", null, "Paris"]'),
    ("people.scores", "int @ (A, B?)", "[[3, 4], null, []]"),
    # On a list that is not optional, a step binds each element as it is.
    ("rows.(f)", "int? @ (A,)", "[5, null, -1]"),
    ("rows.(1)", "int @ (A,)", "[1, 1, 1]"),
    ("rows[true]", "{f: int}? @ (A,)", '[{"f": 5}, null, {"f": -1}]'),
    ("rows.{*}", "{f: int?} @ (A,)", '[{"f": 5}, {"f": null}, {"f": -1}]'),
    (
        "people.{name, n: age + 1}",
        "{name: text, n: int?} @ (A,)",
        '[{"n": 37, "name": "Ada"}, {"n": null, "name": "Bo"}, {"n": 21, "name": "Cy"}]',
    ),
    # group and flatten over values that are not optional, with optional
    # fields elsewhere.
    ("group(people, by: {name}, into: {n: count(it)}).n", "int @ (A,)", "[1, 1, 1]"),
    ("flatten(xs[it < 3].(marks))", "int? @ (A,)", "[6, null, 8, 6, null, 8]"),
    # Operators keep the null inner lists of a list of optional lists.
    ("people.scores + five", "int? @ (A, B?)", "[[8, 9], null, []]"),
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
    ("mark[true]", "non-singleton"),
    ("rows[f > 0]", "not bool?"),
    ("count(marks)", "over optional values is not supported yet"),
    ("count(zs)", "over optional values is not supported yet"),
    ("sum(people.age)", "over optional values is not supported yet"),
    ("count(people.scores)", "over optional values is not supported yet"),
    ("group(people, by: {name}, into: {s: sum(age)})", "over optional values"),
    ("group(rows)", "optional elements is not supported yet"),
    ("group(opt_rows)", "optional list or optional elements is not supported yet"),
    ("group(people, by: {age})", "group key 'age' is optional"),
    ("group(people, by: {a: {b: age}})", "group key 'a' is optional"),
    ("group(xs.{k: mark}, by: {k})", "group key 'k' is optional"),
    ("flatten(grid)", "optional inner lists is not supported yet"),
    ("flatten(nested)", "optional inner lists is not supported yet"),
    # Not implemented yet.
    ("r.(f)", "step on an optional value"),
    ("r.{f}", "step on an optional value"),
    ("ys.(it + 1)", "step on an optional value"),
    ("ys[it > 1]", "step on an optional value"),
    ("people.(scores.(it))", "step on an optional value"),
    # A step on a list of optional lists will bind each optional inner list.
    ("people.scores[it > 3]", "step on an optional value"),
    ("nested.(it)", "step on an optional value"),
    ("transcripts.marks.{a: it}", "step on an optional value"),
]


@pytest.mark.parametrize(("source", "message"), ANNOTATION_ERRORS)
def test_optional_annotation_errors(
    source: str, message: str, optional_catalog: SchemaCatalog
) -> None:
    with pytest.raises(AnnotationError, match=message):
        Builder(optional_catalog).build(Parser().parse(source))
