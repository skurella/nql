import pytest

from nql.errors import AnnotationError
from nql.planner import lqp
from nql.planner.lqp.builder import Builder
from nql.planner.lqp.target import type_of_target
from nql.planner.parser import Parser
from nql.planner.scope import BoundNameFrame, Context, Scope
from nql.span import Span
from nql.types.default_catalog import TYPE_CATALOG
from nql.values import TypeValue
from tests.catalogs import build_casts_catalog

CATALOG = build_casts_catalog()
SPAN = Span(0, 0)


def _target_type(query: str, *, levels: int = 0, field: str | None = None) -> str:
    """The type `type_of_target` gives for an expression of `query`, or its
    error. The expression is found by descending `levels` projections from
    the query's root (each a dot's body, whose input and depth give a context
    of the scope), then to the struct field `field` if given. Its scope is
    the root scope entered in those contexts, in the builder's order."""
    node = Builder(CATALOG).build(Parser().parse(query))
    scope = Scope.root(CATALOG, TYPE_CATALOG)
    for _ in range(levels):
        assert isinstance(node, lqp.ProjectionNode)
        scope = scope.enter(Context(node.input, node.depth), BoundNameFrame(node.input))
        node = node.value
    if field is not None:
        assert isinstance(node, lqp.StructNode)
        node = dict(node.fields)[field]
    try:
        value = type_of_target(node, scope, CATALOG, SPAN)
    except AnnotationError as error:
        return f"error: {error}"
    assert isinstance(value, TypeValue)
    return str(value)


@pytest.mark.parametrize(
    ("query", "levels", "field", "expected"),
    [
        ("float", 0, None, "float"),
        ("list(int?)?", 0, None, "list(int?)?"),
        ("{t: float}.(t)", 1, None, "float"),
        ("single([float])", 0, None, "float"),
        ("rows.{t: float, v: t}", 1, "v", "float"),
        ("float | it", 0, None, "float"),
        ("rows.(float)", 1, None, "float"),
        ("[1, 2].(float)", 1, None, "float"),
        ("xss.(it.(float))", 2, None, "float"),
        ("xss.(it.(list(int)))", 2, None, "list(int)"),
        ("zs.(float)", 1, None, "float"),
        ("zn.(float)", 1, None, "float"),
        ("rows[false].(float)", 1, None, "float"),
        # Not a type, or not one type per row.
        ("rows.(mark)", 1, None, "error: the cast's target is not a type"),
        ("rows.(name)", 1, None, "error: the cast's target is not a type"),
        ("1", 0, None, "error: the cast's target is not a type"),
        ("rows.(weight)", 1, None, "error: the cast's target is not a type"),
        ("rows.({t: float}.t)", 1, None, "float"),
        # Reads its row or data.
        ("[int, float].(it)", 1, None, "error: the cast's target depends on its row"),
        ("[int].(it)", 1, None, "error: the cast's target depends on its row"),
        ("rows.(single(rows.(float)))", 1, None, "error: the cast's target reads data"),
        # An error value the target gives.
        ("list(int? ?)", 0, None, "error: type 'int?' is already optional"),
    ],
)
def test_type_of_target(query: str, levels: int, field: str | None, expected: str) -> None:
    assert _target_type(query, levels=levels, field=field) == expected
