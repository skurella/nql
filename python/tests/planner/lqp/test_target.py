import pytest

from nql.errors import AnnotationError
from nql.planner.lqp.builder import Builder
from nql.planner.lqp.format import TypeFormatter
from nql.planner.parser import Parser
from tests.catalogs import build_casts_catalog

CATALOG = build_casts_catalog()
PARSER = Parser()


def _cast_type(query: str) -> str:
    """The output type of `query`, a cast whose target `type_of_target`
    evaluates while the plan is built, or the annotation error."""
    try:
        node = Builder(CATALOG).build(PARSER.parse(query))
    except AnnotationError as error:
        return f"error: {error}"
    return TypeFormatter().format(node.output_type)


@pytest.mark.parametrize(
    ("query", "expected"),
    [
        ("1::float", "float"),
        ("zs::list(int?)?", "int? @ (A?,)"),
        ("{t: float}.(1::t)", "float"),
        ("1::single([float])", "float"),
        ("rows.{t: float, v: mark::t}", "{t: type, v: float} @ (A,)"),
        ("float | 1::it", "float"),
        ("rows.(mark::float)", "float @ (A,)"),
        ("[1, 2].(it::float)", "float @ (A,)"),
        ("xss.(it.(it::float))", "float @ (A, B)"),
        ("xss.(it::list(int))", "int @ (A, B)"),
        ("zs.(it::float?)", "float? @ (A?,)"),
        ("zn.(it::float?)", "float? @ (A?,)"),
        ("rows[false].(mark::float)", "float @ (A,)"),
        ("rows.(mark::({t: float}.t))", "float @ (A,)"),
        # Not a type, or not one type per row.
        ("rows.(mark::mark)", "error: the cast's target is not a type"),
        ("rows.(mark::name)", "error: the cast's target is not a type"),
        ("1::1", "error: the cast's target is not a type"),
        ("rows.(mark::weight)", "error: the cast's target is not a type"),
        # Reads its row or data.
        ("[int, float].(1::it)", "error: the cast's target depends on its row"),
        ("[int].(1::it)", "error: the cast's target depends on its row"),
        ("rows.(mark::single(rows.(float)))", "error: the cast's target reads data"),
        # Inside `group`'s `into:`, the rows are read through the group's value.
        (
            "group([{t: float, n: 1}], by: {n}, into: {v: 1::single(t)})",
            "error: the cast's target depends on its row",
        ),
        (
            "group([{t: float, n: 1}, {t: int, n: 2}], by: {n}, into: {v: 1::single(t)})",
            "error: the cast's target depends on its row",
        ),
        (
            "group([{t: float, n: 1}], by: {n}, into: {v: 1::single(it.(float))})",
            "error: the cast's target depends on its row",
        ),
        (
            "group([{t: float, n: 1}], by: {n}, into: {g => v: 1::single(g.t)})",
            "error: the cast's target depends on its row",
        ),
        (
            "group([{t: float, n: 1}], by: {n},"
            " into: {c: count(it), v: 1::single([float][c > 0])})",
            "error: the cast's target depends on its row",
        ),
        (
            "group([{t: float, n: 1}], by: {n}, into: {v: t | f => 1.0::single(f)})",
            "error: the cast's target depends on its row",
        ),
        (
            "group([{t: float, n: 1}], by: {n}, into: {v: [1, 2].(1::single(t))})",
            "error: the cast's target depends on its row",
        ),
        (
            "group(rows, by: {code}, into: {v: mark::?list(float)})",
            "{code: text, v: float @ (B?,)} @ (A,)",
        ),
        ("group(rows, by: {code}, into: {v: 1::float})", "{code: text, v: float} @ (A,)"),
        # An error value the target gives.
        ("1::list(int? ?)", "error: type 'int?' is already optional"),
    ],
)
def test_type_of_target(query: str, expected: str) -> None:
    assert _cast_type(query) == expected
