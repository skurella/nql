from collections.abc import Callable

import pytest

from nql.catalog import SchemaCatalog
from nql.types import Alignment, FieldDef, IntType, StructType, TextType

type LqpChecker = Callable[..., bool]


@pytest.mark.parametrize(
    "source",
    ["42", "3.14", '"hello"', "true", "false"],
)
def test_literal_node(lqp_matches_snapshot: LqpChecker, source: str) -> None:
    assert lqp_matches_snapshot(source)


def test_struct_literal_builds_projection_node(lqp_matches_snapshot: LqpChecker) -> None:
    assert lqp_matches_snapshot('{name: "Alice", age: 42}')


def test_struct_output_type(lqp_matches_snapshot: LqpChecker) -> None:
    assert lqp_matches_snapshot("{x: 1}")


def test_nested_struct_builds_nested_nodes(lqp_matches_snapshot: LqpChecker) -> None:
    assert lqp_matches_snapshot("{outer: {inner: 1}}")


def test_field_access_lowers_to_field_access_node(
    lqp_matches_snapshot: LqpChecker,
) -> None:
    assert lqp_matches_snapshot("{x: 1}.x")


def test_projection_lowers_to_projection_node(
    lqp_matches_snapshot: LqpChecker,
) -> None:
    assert lqp_matches_snapshot("{x: 1}{x}")


def test_projection_bare_lowers_to_field_access(
    lqp_matches_snapshot: LqpChecker,
) -> None:
    assert lqp_matches_snapshot("{x: 1}{x}")


def test_projection_star_lowers_to_field_accesses(
    lqp_matches_snapshot: LqpChecker,
) -> None:
    assert lqp_matches_snapshot("{x: 1, y: 2}{*}")


def test_struct_sibling_ref_shares_producer(
    lqp_matches_snapshot: LqpChecker,
) -> None:
    # Sibling ref inside a struct body resolves directly to the bound node —
    # no FieldAccess wrapper. In the SSA output, both fields reference the same %N.
    assert lqp_matches_snapshot("{a: 1, b: a}")


def test_projection_field_access_shared_within_projection(
    lqp_matches_snapshot: LqpChecker,
) -> None:
    # `b` (BareField) and `b` inside `c: b + 2` share one FieldAccessNode —
    # visible as two references to the same %N in the SSA output.
    assert lqp_matches_snapshot("{a: 1}{b: a, c: b + 2}")


def test_bare_field_and_computed_field_self_ref_lower_identically(
    lqp_matches_snapshot: LqpChecker,
) -> None:
    assert lqp_matches_snapshot("{x: 1}{x}")
    assert lqp_matches_snapshot("{x: 1}{x: x}")


def test_projection_input_is_built_once(lqp_matches_snapshot: LqpChecker) -> None:
    # Multiple FieldAccessNodes against the same input share the producer —
    # visible as a single %N struct line referenced by both field_access lines.
    assert lqp_matches_snapshot("{a: 1, b: 2}{a, b}")


def test_binary_expr_builds_binary_expr_node(
    lqp_matches_snapshot: LqpChecker,
) -> None:
    assert lqp_matches_snapshot("1 + 2")


# --- ScanNode (catalog-backed entries) ----------------------------------------


def test_scan_node_for_scalar(lqp_matches_snapshot: LqpChecker) -> None:
    catalog = SchemaCatalog()
    catalog.register("x", IntType(), 7)
    assert lqp_matches_snapshot("x", catalog)


def test_scan_node_for_struct_field_access(lqp_matches_snapshot: LqpChecker) -> None:
    # pt.x lowers to FieldAccessNode(ScanNode("pt"), "x")
    catalog = SchemaCatalog()
    pt_type = StructType(fields=(FieldDef("x", IntType()), FieldDef("y", IntType())))
    catalog.register("pt", pt_type, {"x": 3, "y": 4})
    assert lqp_matches_snapshot("pt.x", catalog)


# --- Tables -------------------------------------------------------------------


def _customer_catalog() -> SchemaCatalog:
    catalog = SchemaCatalog()
    catalog.register(
        "customers",
        StructType(
            fields=(FieldDef("name", TextType()), FieldDef("age", IntType())),
            cardinality=(Alignment(),),
        ),
        [],
    )
    return catalog


def _two_table_catalog() -> SchemaCatalog:
    catalog = _customer_catalog()
    catalog.register(
        "sales",
        StructType(
            fields=(FieldDef("price", IntType()),),
            cardinality=(Alignment(),),
        ),
        [],
    )
    return catalog


@pytest.mark.parametrize(
    "source",
    [
        "customers",
        "customers.name",
        "customers{name, age}",
        "customers{a: age}",
        "customers{a: age + age}",
        "customers{*}",
        "customers{}",
        "customers{x: age}{y: x}",
    ],
)
def test_customer_table_lqp(lqp_matches_snapshot: LqpChecker, source: str) -> None:
    assert lqp_matches_snapshot(source, _customer_catalog())


@pytest.mark.parametrize(
    "source",
    [
        "{c: customers, s: sales}",
        "{c_name: customers.name}",
    ],
)
def test_top_level_struct_with_tables_lqp(lqp_matches_snapshot: LqpChecker, source: str) -> None:
    assert lqp_matches_snapshot(source, _two_table_catalog())
