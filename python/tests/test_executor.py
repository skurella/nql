import pytest

from nql.catalog import SchemaCatalog
from nql.exec.executor import Executor
from nql.planner.annotator import Annotator
from nql.planner.lqp_builder import Builder
from nql.planner.parser import Parser
from nql.types import Alignment, FieldDef, IntType, StructType, TextType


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


# --- Tables --------------------------------------------------------------------


def _customer_catalog() -> SchemaCatalog:
    catalog = SchemaCatalog()
    catalog.register(
        "customers",
        StructType(
            fields=(FieldDef("name", TextType()), FieldDef("age", IntType())),
            cardinality=(Alignment(),),
        ),
        [{"name": "Alice", "age": 30}, {"name": "Bob", "age": 25}],
    )
    return catalog


def _two_table_catalog() -> SchemaCatalog:
    catalog = _customer_catalog()
    catalog.register(
        "sales",
        StructType(
            fields=(FieldDef("total", IntType()),),
            cardinality=(Alignment(),),
        ),
        [{"total": 100}, {"total": 50}, {"total": 75}],
    )
    return catalog


@pytest.mark.parametrize(
    "source,expected",
    [
        ("customers", [{"name": "Alice", "age": 30}, {"name": "Bob", "age": 25}]),
        ("customers.name", ["Alice", "Bob"]),
        ("customers.age", [30, 25]),
        (
            "customers{name, age}",
            [{"name": "Alice", "age": 30}, {"name": "Bob", "age": 25}],
        ),
        ("customers{a: age}", [{"a": 30}, {"a": 25}]),
        ("customers{a: age, b: age}", [{"a": 30, "b": 30}, {"a": 25, "b": 25}]),
        ("customers{a: age + age}", [{"a": 60}, {"a": 50}]),
        ("customers{*}", [{"name": "Alice", "age": 30}, {"name": "Bob", "age": 25}]),
        ("customers{x: age}{y: x}", [{"y": 30}, {"y": 25}]),
        ("customers{}", [dict[str, object](), dict[str, object]()]),
        ("customers{name}.name", ["Alice", "Bob"]),
        # Same-source reference without `as`: per docs/cardinality.md
        # §Reference-Site Lift, the inner `customers` reads at the input's
        # own alignment, pointwise per row. The fresh-alignment + nesting
        # case requires `as` (and a LiftNode at runtime).
        (
            "customers{c: customers.name}",
            [{"c": "Alice"}, {"c": "Bob"}],
        ),
    ],
)
def test_execute_customer_table(parser: Parser, source: str, expected: object) -> None:
    assert _run(parser, source, _customer_catalog()) == expected


@pytest.mark.parametrize(
    "source,expected",
    [
        (
            "{c: customers, s: sales}",
            {
                "c": [{"name": "Alice", "age": 30}, {"name": "Bob", "age": 25}],
                "s": [{"total": 100}, {"total": 50}, {"total": 75}],
            },
        ),
        ("{c_name: customers.name}", {"c_name": ["Alice", "Bob"]}),
        (
            "{a: customers, b: customers}",
            {
                "a": [{"name": "Alice", "age": 30}, {"name": "Bob", "age": 25}],
                "b": [{"name": "Alice", "age": 30}, {"name": "Bob", "age": 25}],
            },
        ),
    ],
)
def test_execute_top_level_struct_holding_tables(
    parser: Parser, source: str, expected: object
) -> None:
    assert _run(parser, source, _two_table_catalog()) == expected
