import pytest

from nql.catalog import SchemaCatalog
from nql.exec.executor import Executor
from nql.planner.annotator import Annotator
from nql.planner.lqp_builder import Builder
from nql.planner.parser import Parser
from nql.types import FieldDef, IntType, StructType


def _run(parser: Parser, source: str, catalog: SchemaCatalog | None = None) -> object:
    catalog = catalog or SchemaCatalog()
    node = parser.parse(source)
    annotator = Annotator(catalog)
    annotator.annotate(node)
    return Executor(catalog).execute(Builder(annotator).build(node))


@pytest.mark.parametrize(
    "source,expected",
    [
        ("42", 42),
        ("0", 0),
        ("3.14", 3.14),
        ("0.5", 0.5),
        ('"hello"', "hello"),
        ("true", True),
        ("false", False),
    ],
)
def test_execute_scalar(parser: Parser, source: str, expected: object) -> None:
    assert _run(parser, source) == expected


def test_execute_bool_is_not_int(parser: Parser) -> None:
    assert type(_run(parser, "true")) is bool


def test_execute_empty_struct(parser: Parser) -> None:
    assert _run(parser, "{}") == {}


def test_execute_struct(parser: Parser) -> None:
    assert _run(parser, '{name: "Alice", age: 42}') == {"name": "Alice", "age": 42}


def test_execute_nested_struct(parser: Parser) -> None:
    assert _run(parser, "{point: {x: 1, y: 2}}") == {"point": {"x": 1, "y": 2}}


def test_execute_field_access(parser: Parser) -> None:
    assert _run(parser, "{x: 1}.x") == 1


def test_execute_field_access_text(parser: Parser) -> None:
    assert _run(parser, '{name: "Alice"}.name') == "Alice"


def test_execute_field_access_chained(parser: Parser) -> None:
    assert _run(parser, "{a: {b: 99}}.a.b") == 99


@pytest.mark.parametrize(
    "source,expected",
    [
        ("1 + 2", 3),
        ("1 + 2.0", 3.0),
        ("10 - 3", 7),
        ("2 * 3", 6),
        ("2 * 3 + 1", 7),
        ("(1 + 2) * 3", 9),
        ("11 / 2", 5),
        ("10 / -4.0", -2.5),
        ("-5", -5),
        ("-(2 + 3)", -5),
    ],
)
def test_execute_arithmetic(parser: Parser, source: str, expected: object) -> None:
    assert _run(parser, source) == expected


def test_execute_field_access_with_arithmetic(parser: Parser) -> None:
    assert _run(parser, "{x: 3}.x * 2") == 6


@pytest.mark.parametrize(
    "source,expected",
    [
        ("{x: 1, y: 2}{x}", {"x": 1}),
        ("{x: 2}{z: x * 3}", {"z": 6}),
        ("{x: 1, y: 2}{*}", {"x": 1, "y": 2}),
        ("{x: 1}{*, y: x + 1}", {"x": 1, "y": 2}),
        ("{a: 1, b: a + 1}", {"a": 1, "b": 2}),
        ("{x: 1}{a: 2, b: a * x}", {"a": 2, "b": 2}),
        ("{a: 1, b: {c: a + 1}}", {"a": 1, "b": {"c": 2}}),
        ("{x: 1, y: 2}{a: x + y}{b: a * 2}", {"b": 6}),
        ("{x: 1}{}", {}),
        ("{x: 1, y: 2}{x: 99, *}", {"x": 99, "y": 2}),
    ],
)
def test_execute_projection(parser: Parser, source: str, expected: object) -> None:
    assert _run(parser, source) == expected


def test_execute_nested_struct_walk_frame(parser: Parser) -> None:
    assert _run(parser, "{a: 1, b: {c: a}}") == {"a": 1, "b": {"c": 1}}


# --- Catalog-backed entries ---------------------------------------------------


def test_execute_catalog_scalar(parser: Parser) -> None:
    catalog = SchemaCatalog()
    catalog.register("x", IntType(), 42)
    assert _run(parser, "x * 2", catalog) == 84


@pytest.mark.parametrize(
    "source,expected",
    [
        ("pt.x", 3),
        ("pt.x + pt.y", 7),
        ("pt{x}", {"x": 3}),
        ("pt{doubled_x: x * 2}", {"doubled_x": 6}),
        ("pt{*}", {"x": 3, "y": 4}),
    ],
)
def test_execute_catalog_struct(parser: Parser, source: str, expected: object) -> None:
    catalog = SchemaCatalog()
    pt_type = StructType(fields=(FieldDef("x", IntType()), FieldDef("y", IntType())))
    catalog.register("pt", pt_type, {"x": 3, "y": 4})
    assert _run(parser, source, catalog) == expected


def test_execute_catalog_local_binding_shadows_catalog(parser: Parser) -> None:
    catalog = SchemaCatalog()
    catalog.register("x", IntType(), 99)
    assert _run(parser, "{x: 1, y: x + 1}.y", catalog) == 2
