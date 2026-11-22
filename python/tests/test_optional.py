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
    # A step on an optional value skips null; its body sees a present value.
    ("r.(f)", "int?", "null"),
    ("r5.(f)", "int?", "5"),
    ("r.(1)", "int?", "null"),
    ("r.{f, g: 1}", "{f: int, g: int}?", "null"),
    ("r5.{f, g: 1}", "{f: int, g: int}?", '{"f": 5, "g": 1}'),
    ("ys.(it + 1)", "int @ (A,)?", "null"),
    ("zs.(it + 1)", "int @ (A,)?", "[2, 3]"),
    ("ys[it > 1]", "int @ (A,)?", "null"),
    ("zs[it > 1]", "int @ (A,)?", "[2]"),
    ("s_null.(count(marks))", "int?", "null"),
    ("s.(marks.(it + g))", "int? @ (A,)?", "[null, null]"),
    ("s_null.(marks.(it + g))", "int? @ (A,)?", "null"),
    ("customer.(address.(city))", "text?", "null"),
    ("people.(scores.(it + 1))", "int @ (A?, B)", "[[4, 5], null, []]"),
    ("people.(scores[it > 3])", "int @ (A?, B)", "[[4], null, []]"),
    (
        "people.{name, top: scores.(it * 2)}",
        "{name: text, top: int @ (B,)?} @ (A,)",
        '[{"name": "Ada", "top": [6, 8]}, {"name": "Bo", "top": null}, {"name": "Cy", "top": []}]',
    ),
    (
        "people.(address.{city, n: name})",
        "{city: text, n: text}? @ (A,)",
        '[{"city": "London", "n": "Ada"}, null, {"city": "Paris", "n": "Cy"}]',
    ),
    ("transcripts.(marks.(it + 1))", "int? @ (A?, B)", "[null, [], [null, 9]]"),
    # `??`, `has_value` and `!` resolve the outermost `?`.
    ("mark ?? 0", "int", "0"),
    ("five ?? 0", "int", "5"),
    ("mark ?? five", "int?", "5"),
    ("mark ?? mark ?? 1", "int", "1"),
    ("mark ?? 0.5", "float", "0.5"),
    ("five ?? 0.5", "float", "5.0"),
    ("price ?? 0", "float", "9.5"),
    ("rows.(f ?? 0)", "int @ (A,)", "[5, 0, -1]"),
    ("rows[(f ?? 0) > 0]", "{f: int}? @ (A,)", '[{"f": 5}]'),
    ("rows[has_value(it)]", "{f: int}? @ (A,)", '[{"f": 5}, {"f": -1}]'),
    ("rows[has_value(it)].(it!.f)", "int @ (A,)", "[5, -1]"),
    ("rows.(it ?? {f: 0})", "{f: int} @ (A,)", '[{"f": 5}, {"f": 0}, {"f": -1}]'),
    ("marks.(it ?? 0)", "int @ (A,)", "[6, 0, 8]"),
    ("r.f ?? 0", "int", "0"),
    ("r ?? r5", "{f: int}?", '{"f": 5}'),
    ("ys ?? xs", "int @ (A,)", "[1, 2, 3]"),
    ("zs ?? xs", "int @ (A,)", "[1, 2]"),
    ("has_value(transcript.marks)", "bool", "false"),
    ("transcripts.(has_value(marks))", "bool @ (A,)", "[false, true, true]"),
    ("has_value(ys)", "bool", "false"),
    ("mark | has_value(it)", "bool", "false"),
    ("five!", "int", "5"),
    ("zs!", "int @ (A,)", "[1, 2]"),
    ("mark!=0", "bool?", "null"),
    ("five! = 5", "bool", "true"),
    # `!` in a body runs only where the step's input is present.
    ("s_null.(g!)", "int?", "null"),
    ("people[has_value(age)][age! > 30].name", "text @ (A,)", '["Ada"]'),
    # Aggregates: count counts nulls, the others reject optional elements;
    # min, max and avg are optional, null for an empty input.
    ("count(marks)", "int", "3"),
    ("sum(marks.(it ?? 0))", "int", "14"),
    ("min(xs)", "int?", "1"),
    ("min(xs[false])", "int?", "null"),
    ("avg(xs[false]) ?? 0", "float", "0.0"),
    ("transcript.(count(marks))", "int?", "null"),
    ("transcripts.(marks.(count(xs)))", "int @ (A?, B)", "[null, [], [3, 3]]"),
    ("people.(scores.(max(xs)! + it))", "int @ (A?, B)", "[[6, 7], null, []]"),
    ("any(people.(has_value(age)))", "bool", "true"),
    (
        "group(people, by: {a: age ?? 0}, into: {n: count(it)})",
        "{a: int, n: int} @ (A,)",
        '[{"a": 36, "n": 1}, {"a": 0, "n": 1}, {"a": 20, "n": 1}]',
    ),
    (
        "group(people, by: {name}, into: {c: count(it.age)})",
        "{name: text, c: int} @ (A,)",
        '[{"c": 1, "name": "Ada"}, {"c": 1, "name": "Bo"}, {"c": 1, "name": "Cy"}]',
    ),
    (
        "people.scores.(group(rows[false].(it!), into: {n: count(it)}))",
        "{f: int, n: int} @ (A?, B, C)",
        "[[[], []], null, []]",
    ),
    # A skipped row stays skipped through lifts into empty lists.
    ("r.(1 / count(xs[false].(f)))", "float?", "null"),
    ("r.(x => min(xs[false].(x.f))!)", "int?", "null"),
    ("s_null.(1 / count(group(xs[false].{a: g ?? 0})))", "float?", "null"),
    # Aggregates, group and flatten carry null: a null list gives null.
    ("count(zs)", "int?", "2"),
    ("count(ys)", "int?", "null"),
    ("zs | count(it)", "int?", "2"),
    ("min(empty_zs)", "int?", "null"),
    ("count(transcript.marks)", "int?", "null"),
    ("transcripts.(count(marks))", "int? @ (A,)", "[null, 0, 2]"),
    ("people.(sum(scores))", "int? @ (A,)", "[7, null, 0]"),
    ("flatten(ys.(xs))", "int @ (A,)?", "null"),
    # flatten skips a null inner list.
    ("flatten(nested)", "int @ (A,)", "[1, 2]"),
    ("flatten(transcripts.marks)", "int? @ (A,)", "[null, 8]"),
    # Null keys form one group.
    (
        "group(xs.{k: mark}, by: {k}, into: {n: count(it)})",
        "{k: int?, n: int} @ (A,)",
        '[{"k": null, "n": 3}]',
    ),
    (
        "group(people, by: {a: address}, into: {n: count(it)}).n",
        "int @ (A,)",
        "[1, 1, 1]",
    ),
    # Errors propagate only from the rows a body applies to.
    ("xs[false].(1 / 0)", "float @ (A,)", "[]"),
    ("r.(1 / 0)", "float?", "null"),
    ("r.{a: 1 / 0}", "{a: float}?", "null"),
    ("r.(s.(1 / 0))", "float?", "null"),
    ("s.(r.(1 / 0))", "float?", "null"),
    ("people.(address.(age!))", "int? @ (A,)", "[36, null, 20]"),
    ("people[has_value(age) and age! > 30].name", "text @ (A,)", '["Ada"]'),
    ("rows.(has_value(it) and it!.f > 0)", "bool @ (A,)", "[true, false, false]"),
    ("has_value(mark) and mark! > 0", "bool", "false"),
    ("{x: mark, y: has_value(x) and x! > 0}", "{x: int?, y: bool}", '{"x": null, "y": false}'),
    ("xs.(false and 1 // 0 = 0)", "bool @ (A,)", "[false, false, false]"),
    ("xs.(it > 1 and 1 // it = 0)", "bool @ (A,)", "[false, true, true]"),
    ("five ?? 1 // 0", "int", "5"),
    ("zs ?? xs.(1 // 0)", "int @ (A,)", "[1, 2]"),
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
    ("rows[f > 0]", "not bool?"),
    ("people[age > 30]", "not bool?"),
    ("r.(f ?? 0)", "needs an optional value"),
    ("xs ?? 0", "needs an optional value"),
    ("marks ?? 0", "needs an optional value"),
    ("mark ?? xs", "fallback must have the type"),
    ("mark > five ?? 0", "fallback must have the type"),
    ("has_value(xs)", "needs an optional value"),
    ("has_value(marks)", "needs an optional value"),
    ("xs!", "needs an optional value"),
    ("sum(marks)", "elements that are not optional"),
    ("sum(people.age)", "elements that are not optional"),
    ("group(rows)", "elements that are not optional"),
]


@pytest.mark.parametrize(("source", "message"), ANNOTATION_ERRORS)
def test_optional_annotation_errors(
    source: str, message: str, optional_catalog: SchemaCatalog
) -> None:
    with pytest.raises(AnnotationError, match=message):
        Builder(optional_catalog).build(Parser().parse(source))


# (query, part of the execution error)
EXECUTION_ERRORS: list[tuple[str, str]] = [
    ("mark!", "found null"),
    ("s.(g!)", "found null"),
    ("r5.(1 / 0)", "division by zero"),
    ("mark ?? 1 // 0", "division by zero"),
    ("ys ?? xs.(1 // 0)", "division by zero"),
    # Left side decides, but the right side is a list: not guarded (a gap).
    ("false and xs.(1 // 0 = 0)", "division by zero"),
]


@pytest.mark.parametrize(("source", "message"), EXECUTION_ERRORS)
def test_optional_execution_errors(
    source: str, message: str, optional_catalog: SchemaCatalog
) -> None:
    plan = Builder(optional_catalog).build(Parser().parse(source))
    with pytest.raises(ExecutionError, match=message):
        CheckedExecutor(optional_catalog).execute(plan)
