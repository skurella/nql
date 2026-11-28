"""Dynamic values, steps over them and casts (docs/2026-11-28
semi-structured.md), over the doc's sample file: `events` is the file as a
list of dynamic values, `doc` as one dynamic value."""

import pytest

from nql.errors import AnnotationError, ExecutionError, ParseError
from nql.exec.executor import Executor
from nql.planner.lqp.builder import Builder
from nql.planner.lqp.format import TypeFormatter
from nql.planner.parser import Parser
from nql.values import Value
from tests.dynamic_catalog import build_dynamic_catalog
from tests.type_checked_executor import TypeCheckedExecutor


def _run(query: str) -> tuple[Value, str]:
    catalog = build_dynamic_catalog()
    root = Builder(catalog).build(Parser().parse(query))
    result = TypeCheckedExecutor(catalog).execute(root)
    return result, TypeFormatter().format(root.output_type)


# Each query, its result and its type.
CASES: list[tuple[str, Value, str]] = [
    # Navigate, then cast.
    ("events.(it.user.name)", ["Ann", "Bob", None, "Cy"], "dynamic? @ (A,)"),
    ("events.(it.id::int + 1)", [2, 3, 4, 5], "int @ (A,)"),
    # Steps look inside a JSON array; the result stays one dynamic value.
    ("doc.user.name", ["Ann", "Bob", None, "Cy"], "dynamic?"),
    ("doc.(user.name)", ["Ann", "Bob", None, "Cy"], "dynamic?"),
    ("doc::list(dynamic).(it.user.name)", ["Ann", "Bob", None, "Cy"], "dynamic? @ (A,)"),
    ("events.(it.tags.(it::text))", [["new", "vip"], "vip", None, []], "dynamic? @ (A,)"),
    (
        'events.(it.tags.(it::text = "vip"))',
        [[False, True], True, None, []],
        "dynamic? @ (A,)",
    ),
    ('events.(tags[it::text = "vip"])', [["vip"], "vip", None, []], "dynamic? @ (A,)"),
    ("doc[id::int > 2].id", [3, 4], "dynamic?"),
    ("doc.{n: id::int}", [{"n": 1}, {"n": 2}, {"n": 3}, {"n": 4}], "dynamic?"),
    # A step after a field read binds the elements of each field value, as on
    # a typed path; in parentheses, it binds the elements of the whole value.
    ("doc.amount.(it::?float)", [10.0, 12.5, None, [3.0, 4.0]], "dynamic?"),
    ("(doc.amount).(it::?float)", [10.0, 12.5, None, None], "dynamic?"),
    ("events.tags.(it::?text)", [["new", "vip"], "vip", None, []], "dynamic? @ (A,)"),
    ("(events.tags).(it::?text)", [None, "vip", None, None], "text? @ (A,)"),
    ('doc.tags[it::text = "vip"]', [["vip"], "vip", None, []], "dynamic?"),
    (
        "events.user.{n: name::?text}",
        [{"n": "Ann"}, {"n": "Bob"}, None, {"n": "Cy"}],
        "dynamic? @ (A,)",
    ),
    (
        "doc[id::int < 3].user.{n: name::text, e: id::?int}",
        [{"n": "Ann", "e": None}, {"n": "Bob", "e": None}],
        "dynamic?",
    ),
    # A path that splits inside a step body, then a field and a step: the
    # builder's own AST nodes stay distinct.
    ("doc.(it.tags[has_value(it)]).id.(it)", [[None, None], None, None, []], "dynamic?"),
    ("doc.(x => x.tags.(it)).id.(it)", [[None, None], None, None, []], "dynamic?"),
    # A bare name read from a dynamic element is a field read of it.
    ("doc.(tags.(it::text))", [["new", "vip"], "vip", None, []], "dynamic?"),
    # One null: JSON null and a missing field.
    ("events.(has_value(it.user))", [True, True, False, True], "bool @ (A,)"),
    ("events.(has_value(it.tags))", [True, True, False, True], "bool @ (A,)"),
    # `.f` on a number, a text or a bool gives null.
    ("events.(it.amount.value)", [None, None, None, [None, None]], "dynamic? @ (A,)"),
    ("events.(it.tags.label)", [[None, None], None, None, []], "dynamic? @ (A,)"),
    # A cast if, and conversion.
    ("events.(it.user.age::?int)", [34, None, None, 41], "int? @ (A,)"),
    ("events.(it.amount::?float)", [10.0, 12.5, None, None], "float? @ (A,)"),
    ("events[has_value(it.amount::?float)].(it.id::int)", [1, 2], "int @ (A,)"),
    ("sum(events.(amount::?float ?? 0.0))", 22.5, "float"),
    (
        "events.(it.user::?struct{name: text, age: int?})",
        [{"name": "Ann", "age": 34}, {"name": "Bob", "age": None}, None, {"name": "Cy", "age": 41}],
        "{name: text, age: int?}? @ (A,)",
    ),
    ("events.(it.tags::?list(text))", [["new", "vip"], None, None, []], "text @ (A, B?)"),
    ("count(doc::list(dynamic))", 4, "int"),
    ("events.(it.id::text)", ["1", "2", "3", "4"], "text @ (A,)"),
    ('events.("41"::int)', [41, 41, 41, 41], "int @ (A,)"),
    ("events.(it.id::int::dynamic)", [1, 2, 3, 4], "dynamic @ (A,)"),
    ('events.("１２"::?int)', [None, None, None, None], "int? @ (A,)"),
    (
        "events.({b: 1, a: id::int}::struct{a: int, c: text?})",
        [{"a": 1, "c": None}, {"a": 2, "c": None}, {"a": 3, "c": None}, {"a": 4, "c": None}],
        "{a: int, c: text?} @ (A,)",
    ),
    (
        "events.({t: tags}::?struct{t: list(text)})",
        [{"t": ["new", "vip"]}, None, None, {"t": []}],
        "{t: text @ (B,)}? @ (A,)",
    ),
    (
        "events.({a: id::int}::struct{a: float?})",
        [{"a": 1.0}, {"a": 2.0}, {"a": 3.0}, {"a": 4.0}],
        "{a: float?} @ (A,)",
    ),
    # A bare name falls back to the innermost dynamic element.
    ("events.(id::int)", [1, 2, 3, 4], "int @ (A,)"),
    ("events.(idd::?int)", [None, None, None, None], "int? @ (A,)"),
    (
        "{cutoff: 2, late: events[it.id::int > cutoff].(id::int)}",
        {"cutoff": 2, "late": [3, 4]},
        "{cutoff: int, late: int @ (A,)}",
    ),
    (
        "{id: 0, rows: events.(id::int)}",
        {"id": 0, "rows": [0, 0, 0, 0]},
        "{id: int, rows: int @ (A,)}",
    ),
    (
        "events::struct{id: int, user: dynamic?}.{id, name: user.name::?text}",
        [
            {"id": 1, "name": "Ann"},
            {"id": 2, "name": "Bob"},
            {"id": 3, "name": None},
            {"id": 4, "name": "Cy"},
        ],
        "{id: int, name: text?} @ (A,)",
    ),
    # The innermost dynamic element claims the name: inside `tags`, `id` is
    # the tag's.
    ("events.(tags.(id))", [[None, None], None, None, []], "dynamic? @ (A,)"),
    ("events.(e => e.tags.(e.id::int))", [[1, 1], 2, None, []], "dynamic? @ (A,)"),
    # entries.
    (
        "events.(entries(user).key)",
        [["name", "age"], ["name"], None, ["name", "age"]],
        "text @ (A, B?)",
    ),
    ("events.(count(entries(it)))", [4, 4, 3, 4], "int? @ (A,)"),
]


@pytest.mark.parametrize(("query", "expected", "expected_type"), CASES)
def test_dynamic(query: str, expected: Value, expected_type: str) -> None:
    result, result_type = _run(query)
    assert result == expected
    assert result_type == expected_type


@pytest.mark.parametrize(
    ("query", "message"),
    [
        ("events.(it.id + 1)", "operator '\\+' takes no dynamic operand"),
        ("events.(-it.id)", "unary '-' takes no dynamic operand"),
        ("sum(events.(it.amount))", "aggregate 'sum' takes no dynamic elements"),
        ("count(doc)", "aggregate 'count' operand is one dynamic value, not a list"),
        ("events.{*}", "'*' needs a struct input to expand"),
        ("events.(it::integer)", "unknown type 'integer'"),
        ("events.(it.id::int::list(int))", "only a dynamic value can be cast to a list"),
        ("events.(it.id::int::bool)", "cannot cast between these types"),
        ("events.({a: 1}::struct{b: int})", "field 'b' is missing and not optional"),
        ("events.({a: 1}::struct{a: bool})", "field 'a': cannot cast between these types"),
        ("events.({a: 1}::int)", "a struct casts only to a struct or to dynamic"),
        ("events.(it::struct{a: int, a: text})", "duplicate field 'a'"),
        ("entries(events.(it.id::int))", "entries takes a dynamic value"),
    ],
)
def test_dynamic_annotation_error(query: str, message: str) -> None:
    with pytest.raises(AnnotationError, match=message):
        _run(query)


@pytest.mark.parametrize(
    ("query", "message"),
    [
        ("events.(it.user.age::int)", "cannot cast null to int"),
        ("events.(it.amount::float)", "cannot cast null to float"),
        ("events.(it.user::struct{name: text, age: int})", "cannot cast "),
        ("events.(it.tags::list(text))", 'cannot cast "vip" to list\\(text\\)'),
        ('events.("x"::int)', 'cannot cast "x" to int'),
    ],
)
def test_dynamic_execution_error(query: str, message: str) -> None:
    with pytest.raises(ExecutionError, match=message):
        _run(query)


def test_unknown_applied_type() -> None:
    with pytest.raises(ParseError, match="unknown type 'list2'"):
        _run("events.(it::list2(int))")


def test_plain_executor_agrees() -> None:
    """The type-checked executor adds checks only."""
    catalog = build_dynamic_catalog()
    root = Builder(catalog).build(Parser().parse("doc.(user.name)"))
    assert Executor(catalog).execute(root) == ["Ann", "Bob", None, "Cy"]
