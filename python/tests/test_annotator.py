from collections.abc import Callable

import pytest

from nql.catalog import SchemaCatalog
from nql.planner import ast
from nql.planner.annotator import Annotator
from nql.planner.parser import Parser
from nql.types import (
    Alignment,
    BoolType,
    FieldDef,
    FloatType,
    IntType,
    StructType,
    TextType,
)

type AnnotationErrorChecker = Callable[..., bool]


def annotate(node: ast.Expression) -> Annotator:
    annotator = Annotator(SchemaCatalog())
    annotator.annotate(node)
    return annotator


def _type_of(parser: Parser, source: str) -> object:
    node = parser.parse(source)
    return annotate(node).type_of(node)


@pytest.mark.parametrize(
    "source,expected_type",
    [
        ("0", IntType()),
        ("1.0", FloatType()),
        ('"text"', TextType()),
        ("true", BoolType()),
        ("false", BoolType()),
    ],
)
def test_scalar_type_annotation(parser: Parser, source: str, expected_type: object) -> None:
    assert _type_of(parser, source) == expected_type


def test_empty_struct_annotates(parser: Parser) -> None:
    assert _type_of(parser, "{}") == StructType(fields=())


def test_struct_annotates_field_types(parser: Parser) -> None:
    assert _type_of(parser, '{name: "Alice", age: 42}') == StructType(
        fields=(FieldDef("name", TextType()), FieldDef("age", IntType()))
    )


def test_nested_struct_annotates(parser: Parser) -> None:
    inner = StructType(fields=(FieldDef("x", IntType()), FieldDef("y", IntType())))
    assert _type_of(parser, "{point: {x: 1, y: 2}}") == StructType(
        fields=(FieldDef("point", inner),)
    )


def test_duplicate_field_raises(annotation_error_matches_snapshot: AnnotationErrorChecker) -> None:
    assert annotation_error_matches_snapshot("{x: 1, x: 2}")


def test_field_access_annotates_scalar(parser: Parser) -> None:
    assert _type_of(parser, "{x: 1}.x") == IntType()


def test_field_access_annotates_nested(parser: Parser) -> None:
    assert _type_of(parser, "{a: {b: 2}}.a.b") == IntType()


def test_field_access_unknown_field_raises(
    annotation_error_matches_snapshot: AnnotationErrorChecker,
) -> None:
    assert annotation_error_matches_snapshot("{x: 1}.y")


def test_field_access_on_non_struct_raises(
    annotation_error_matches_snapshot: AnnotationErrorChecker,
) -> None:
    assert annotation_error_matches_snapshot("{x: 1}.x.z")


@pytest.mark.parametrize(
    "source,expected_type",
    [
        ("1 + 2", IntType()),
        ("1 - 2", IntType()),
        ("2 * 3", IntType()),
        ("1 + 2.0", FloatType()),
        ("1.0 + 2", FloatType()),
        ("10 / 4.0", FloatType()),
        ("10.0 / 4", FloatType()),
        ("1 / 1", IntType()),
    ],
)
def test_binary_expr_type(parser: Parser, source: str, expected_type: object) -> None:
    assert _type_of(parser, source) == expected_type


@pytest.mark.parametrize("source", ['"x" + 1', "true + 1", '"a" * 2'])
def test_binary_expr_type_error(
    annotation_error_matches_snapshot: AnnotationErrorChecker, source: str
) -> None:
    assert annotation_error_matches_snapshot(source)


@pytest.mark.parametrize("source,expected_type", [("-1", IntType()), ("-1.0", FloatType())])
def test_unary_neg_type(parser: Parser, source: str, expected_type: object) -> None:
    assert _type_of(parser, source) == expected_type


def test_unary_neg_type_error(
    annotation_error_matches_snapshot: AnnotationErrorChecker,
) -> None:
    assert annotation_error_matches_snapshot('-"x"')


# --- Field refs & projections -----------------------------------------------


def test_name_ref_without_scope_raises(
    annotation_error_matches_snapshot: AnnotationErrorChecker,
) -> None:
    assert annotation_error_matches_snapshot("x")


def test_projection_bare_field(parser: Parser) -> None:
    assert _type_of(parser, "{x: 1}{x}") == StructType(fields=(FieldDef("x", IntType()),))


def test_projection_computed_field(parser: Parser) -> None:
    assert _type_of(parser, "{x: 1, y: 2}{z: x + y}") == StructType(
        fields=(FieldDef("z", IntType()),)
    )


def test_projection_star(parser: Parser) -> None:
    assert _type_of(parser, "{x: 1}{*}") == StructType(fields=(FieldDef("x", IntType()),))


def test_struct_sequential_scoping_works(parser: Parser) -> None:
    assert _type_of(parser, "{a: 1, b: a}") == StructType(
        fields=(FieldDef("a", IntType()), FieldDef("b", IntType()))
    )


def test_struct_forward_reference_raises(
    annotation_error_matches_snapshot: AnnotationErrorChecker,
) -> None:
    assert annotation_error_matches_snapshot("{b: a, a: 1}")


def test_projection_sequential_scoping_works(parser: Parser) -> None:
    annotate(parser.parse("{x: 1}{a: 1, b: a}"))


def test_projection_forward_reference_raises(
    annotation_error_matches_snapshot: AnnotationErrorChecker,
) -> None:
    assert annotation_error_matches_snapshot("{x: 1}{b: c, c: 1}")


def test_walk_frame_across_nested_struct(parser: Parser) -> None:
    annotate(parser.parse("{a: 1, b: {c: a}}"))


def test_projection_on_non_struct_raises(
    annotation_error_matches_snapshot: AnnotationErrorChecker,
) -> None:
    assert annotation_error_matches_snapshot("42{x}")


def test_projection_unknown_bare_field_raises(
    annotation_error_matches_snapshot: AnnotationErrorChecker,
) -> None:
    assert annotation_error_matches_snapshot("{x: 1}{y}")


def test_projection_duplicate_computed_raises(
    annotation_error_matches_snapshot: AnnotationErrorChecker,
) -> None:
    assert annotation_error_matches_snapshot("{x: 1}{x: 1, x: 2}")


def test_projection_bare_field_is_structural(
    annotation_error_matches_snapshot: AnnotationErrorChecker,
) -> None:
    # z exists via walk-frame in inner struct, but BareField requires input_frame hit
    assert annotation_error_matches_snapshot("{x: 1, y: {z: 2}}{z}")


def test_empty_projection(parser: Parser) -> None:
    assert _type_of(parser, "{x: 1}{}") == StructType(fields=())


def test_chained_projection(parser: Parser) -> None:
    assert _type_of(parser, "{x: 1, y: 2}{a: x + y}{b: a * 2}") == StructType(
        fields=(FieldDef("b", IntType()),)
    )


def test_star_skips_already_seen(parser: Parser) -> None:
    assert _type_of(parser, "{x: 1, y: 2}{x: 99, *}") == StructType(
        fields=(FieldDef("x", IntType()), FieldDef("y", IntType()))
    )


def test_computed_after_star_raises_duplicate(
    annotation_error_matches_snapshot: AnnotationErrorChecker,
) -> None:
    assert annotation_error_matches_snapshot("{x: 1, y: 2}{*, x: 99}")


def test_projection_duplicate_bare_raises(
    annotation_error_matches_snapshot: AnnotationErrorChecker,
) -> None:
    assert annotation_error_matches_snapshot("{x: 1}{x, x}")


@pytest.mark.parametrize(
    "source",
    [
        "{a: 1}{}{b: a}",
        "{x: 1}{a: x + 1}{b: x}",
    ],
)
def test_walk_frame_does_not_cross_projection_boundary(
    annotation_error_matches_snapshot: AnnotationErrorChecker, source: str
) -> None:
    assert annotation_error_matches_snapshot(source)


# --- SchemaFrame / catalog resolution -----------------------------------------


def test_catalog_name_resolves_to_registered_type(parser: Parser) -> None:
    catalog = SchemaCatalog()
    catalog.register("x", IntType(), 42)
    node = parser.parse("x")
    ann = Annotator(catalog)
    ann.annotate(node)
    assert ann.type_of(node) == IntType()


def test_catalog_local_binding_shadows_catalog(parser: Parser) -> None:
    catalog = SchemaCatalog()
    catalog.register("x", IntType(), 99)
    node = parser.parse("{x: 1, y: x + 1}.y")
    ann = Annotator(catalog)
    ann.annotate(node)
    assert ann.type_of(node) == IntType()


# --- Tables ------------------------------------------------------------------


def _customer_catalog() -> tuple[SchemaCatalog, Alignment]:
    catalog = SchemaCatalog()
    a = Alignment()
    catalog.register(
        "customers",
        StructType(
            fields=(FieldDef("name", TextType()), FieldDef("age", IntType())),
            cardinality=(a,),
        ),
        [],
    )
    return catalog, a


def _two_table_catalog() -> tuple[SchemaCatalog, Alignment, Alignment]:
    catalog, a = _customer_catalog()
    b = Alignment()
    catalog.register(
        "sales",
        StructType(fields=(FieldDef("price", IntType()),), cardinality=(b,)),
        [],
    )
    return catalog, a, b


def _customer_orders_catalog() -> tuple[SchemaCatalog, Alignment, Alignment]:
    catalog = SchemaCatalog()
    customer_alignment = Alignment()
    order_alignment = Alignment()
    order_type = StructType(
        fields=(FieldDef("order_id", IntType()), FieldDef("total", IntType())),
        cardinality=(order_alignment,),
    )
    catalog.register(
        "customers",
        StructType(
            fields=(FieldDef("name", TextType()), FieldDef("orders", order_type)),
            cardinality=(customer_alignment,),
        ),
        [],
    )
    return catalog, customer_alignment, order_alignment


def _customer_orders_returns_catalog() -> tuple[SchemaCatalog, Alignment, Alignment, Alignment]:
    catalog = SchemaCatalog()
    customer_alignment = Alignment()
    order_alignment = Alignment()
    return_alignment = Alignment()
    order_type = StructType(
        fields=(FieldDef("order_id", IntType()),),
        cardinality=(order_alignment,),
    )
    return_type = StructType(
        fields=(FieldDef("return_id", IntType()),),
        cardinality=(return_alignment,),
    )
    catalog.register(
        "customers",
        StructType(
            fields=(
                FieldDef("orders", order_type),
                FieldDef("returns", return_type),
            ),
            cardinality=(customer_alignment,),
        ),
        [],
    )
    return catalog, customer_alignment, order_alignment, return_alignment


def _overlapping_suffix_catalog() -> SchemaCatalog:
    catalog = SchemaCatalog()
    customer_alignment = Alignment()
    order_alignment = Alignment()
    item_alignment = Alignment()
    return_alignment = item_alignment
    return_line_alignment = Alignment()
    order_item_type = StructType(
        fields=(FieldDef("sku", IntType()),),
        cardinality=(item_alignment,),
    )
    order_type = StructType(
        fields=(FieldDef("items", order_item_type),),
        cardinality=(order_alignment,),
    )
    return_line_type = StructType(
        fields=(FieldDef("id", IntType()),),
        cardinality=(return_line_alignment,),
    )
    return_type = StructType(
        fields=(FieldDef("lines", return_line_type),),
        cardinality=(return_alignment,),
    )
    catalog.register(
        "customers",
        StructType(
            fields=(
                FieldDef("orders", order_type),
                FieldDef("returns", return_type),
            ),
            cardinality=(customer_alignment,),
        ),
        [],
    )
    return catalog


def _annotate(parser: Parser, source: str, catalog: SchemaCatalog) -> object:
    node = parser.parse(source)
    ann = Annotator(catalog)
    ann.annotate(node)
    return ann.type_of(node)


def test_table_scan_type(parser: Parser) -> None:
    catalog, a = _customer_catalog()
    assert _annotate(parser, "customers", catalog) == StructType(
        fields=(FieldDef("name", TextType()), FieldDef("age", IntType())),
        cardinality=(a,),
    )


def test_table_field_access_lifts(parser: Parser) -> None:
    catalog, a = _customer_catalog()
    assert _annotate(parser, "customers.name", catalog) == TextType(cardinality=(a,))


def test_table_projection_bare_field_identity_copy(parser: Parser) -> None:
    catalog, a = _customer_catalog()
    # Output FieldDef stores cardinality relative to struct K=(a,) — i.e. ()
    assert _annotate(parser, "customers{name, age}", catalog) == StructType(
        fields=(FieldDef("name", TextType()), FieldDef("age", IntType())),
        cardinality=(a,),
    )


def test_table_projection_computed_field_lowers(parser: Parser) -> None:
    catalog, a = _customer_catalog()
    # `age` annotates effectively as int@(a,); lowered to int@() for storage.
    assert _annotate(parser, "customers{a: age}", catalog) == StructType(
        fields=(FieldDef("a", IntType()),), cardinality=(a,)
    )


def test_table_projection_arithmetic_equal_cardinality(parser: Parser) -> None:
    catalog, a = _customer_catalog()
    assert _annotate(parser, "customers{a: age + age}", catalog) == StructType(
        fields=(FieldDef("a", IntType()),), cardinality=(a,)
    )


def test_table_projection_star(parser: Parser) -> None:
    catalog, a = _customer_catalog()
    assert _annotate(parser, "customers{*}", catalog) == StructType(
        fields=(FieldDef("name", TextType()), FieldDef("age", IntType())),
        cardinality=(a,),
    )


def test_table_chained_projection_no_double_lift(parser: Parser) -> None:
    catalog, a = _customer_catalog()
    # The relative-storage convention prevents int @ (a, a). Outer reads x
    # via InputResolution against the inner ProjectionNode (cardinality (a,))
    # and lifts x's relative () to effective (a,); lower for storage = ().
    assert _annotate(parser, "customers{x: age}{y: x}", catalog) == StructType(
        fields=(FieldDef("y", IntType()),), cardinality=(a,)
    )


def test_top_level_struct_holds_unrelated_tables(parser: Parser) -> None:
    catalog, a, b = _two_table_catalog()
    # Outer struct K=(); fields stored as effective (relative-to-() is identity).
    assert _annotate(parser, "{c: customers, s: sales}", catalog) == StructType(
        fields=(
            FieldDef(
                "c",
                StructType(
                    fields=(FieldDef("name", TextType()), FieldDef("age", IntType())),
                    cardinality=(a,),
                ),
            ),
            FieldDef(
                "s",
                StructType(fields=(FieldDef("price", IntType()),), cardinality=(b,)),
            ),
        ),
    )


def test_table_projection_lifts_literal_binding(parser: Parser) -> None:
    catalog, alignment = _customer_catalog()
    assert _annotate(parser, "customers{tag: 1}", catalog) == StructType(
        fields=(FieldDef("tag", IntType()),), cardinality=(alignment,)
    )


def test_table_projection_lifts_scalar_binary_operand(parser: Parser) -> None:
    catalog, alignment = _customer_catalog()
    assert _annotate(parser, "customers{doubled: age * 2}", catalog) == StructType(
        fields=(FieldDef("doubled", IntType()),), cardinality=(alignment,)
    )


def test_table_projection_lifts_nested_struct(parser: Parser) -> None:
    catalog, alignment = _customer_catalog()
    assert _annotate(parser, "customers{meta: {n: name, c: age * 2}}", catalog) == StructType(
        fields=(
            FieldDef(
                "meta",
                StructType(fields=(FieldDef("n", TextType()), FieldDef("c", IntType()))),
            ),
        ),
        cardinality=(alignment,),
    )


def test_table_projection_lifts_unrelated_direct_column_binding(parser: Parser) -> None:
    catalog, customer_alignment, sales_alignment = _two_table_catalog()
    assert _annotate(parser, "customers{x: sales.price}", catalog) == StructType(
        fields=(FieldDef("x", IntType(cardinality=(sales_alignment,))),),
        cardinality=(customer_alignment,),
    )


def test_table_projection_lifts_unrelated_direct_column_binding_after_bare_field(
    parser: Parser,
) -> None:
    catalog, customer_alignment, sales_alignment = _two_table_catalog()
    assert _annotate(parser, "customers{name, totals: sales.price}", catalog) == StructType(
        fields=(
            FieldDef("name", TextType()),
            FieldDef("totals", IntType(cardinality=(sales_alignment,))),
        ),
        cardinality=(customer_alignment,),
    )


def test_table_projection_lifts_unrelated_direct_table_binding(parser: Parser) -> None:
    catalog, customer_alignment, sales_alignment = _two_table_catalog()
    assert _annotate(parser, "customers{name, sales: sales}", catalog) == StructType(
        fields=(
            FieldDef("name", TextType()),
            FieldDef(
                "sales",
                StructType(fields=(FieldDef("price", IntType()),), cardinality=(sales_alignment,)),
            ),
        ),
        cardinality=(customer_alignment,),
    )


def test_table_projection_struct_can_embed_unrelated_table_field(parser: Parser) -> None:
    catalog, customer_alignment, sales_alignment = _two_table_catalog()
    assert _annotate(parser, "customers{report: {name: name, totals: sales.price}}", catalog) == (
        StructType(
            fields=(
                FieldDef(
                    "report",
                    StructType(
                        fields=(
                            FieldDef("name", TextType()),
                            FieldDef("totals", IntType(cardinality=(sales_alignment,))),
                        )
                    ),
                ),
            ),
            cardinality=(customer_alignment,),
        )
    )


def test_empty_table_projection(parser: Parser) -> None:
    catalog, a = _customer_catalog()
    assert _annotate(parser, "customers{}", catalog) == StructType(fields=(), cardinality=(a,))


def test_nested_table_field_access_composes_cardinality(parser: Parser) -> None:
    catalog, customer_alignment, order_alignment = _customer_orders_catalog()
    assert _annotate(parser, "customers.orders.total", catalog) == IntType(
        cardinality=(customer_alignment, order_alignment)
    )


def test_outer_projection_stores_nested_table_relative_to_row(parser: Parser) -> None:
    catalog, customer_alignment, order_alignment = _customer_orders_catalog()
    assert _annotate(parser, "customers{orders}", catalog) == StructType(
        fields=(
            FieldDef(
                "orders",
                StructType(
                    fields=(FieldDef("order_id", IntType()), FieldDef("total", IntType())),
                    cardinality=(order_alignment,),
                ),
            ),
        ),
        cardinality=(customer_alignment,),
    )


def test_outer_projection_constructs_struct_with_nested_table(parser: Parser) -> None:
    catalog, customer_alignment, order_alignment = _customer_orders_catalog()
    assert _annotate(
        parser, "customers{profile: {name: name, orders: orders}}", catalog
    ) == StructType(
        fields=(
            FieldDef(
                "profile",
                StructType(
                    fields=(
                        FieldDef("name", TextType()),
                        FieldDef(
                            "orders",
                            StructType(
                                fields=(
                                    FieldDef("order_id", IntType()),
                                    FieldDef("total", IntType()),
                                ),
                                cardinality=(order_alignment,),
                            ),
                        ),
                    ),
                ),
            ),
        ),
        cardinality=(customer_alignment,),
    )


def test_nested_table_projection_constructs_struct(parser: Parser) -> None:
    catalog, customer_alignment, order_alignment = _customer_orders_catalog()
    assert _annotate(
        parser,
        "customers.orders{wrapped: {id: order_id, doubled: total * 2}}",
        catalog,
    ) == StructType(
        fields=(
            FieldDef(
                "wrapped",
                StructType(fields=(FieldDef("id", IntType()), FieldDef("doubled", IntType()))),
            ),
        ),
        cardinality=(customer_alignment, order_alignment),
    )


def test_nested_struct_field_fit_absorbs_shared_outer_prefix(parser: Parser) -> None:
    catalog, customer_alignment, order_alignment, return_alignment = (
        _customer_orders_returns_catalog()
    )
    assert _annotate(
        parser,
        "customers.orders{mix: {order_id: order_id, returns: customers.returns.return_id}}",
        catalog,
    ) == StructType(
        fields=(
            FieldDef(
                "mix",
                StructType(
                    fields=(
                        FieldDef("order_id", IntType()),
                        FieldDef("returns", IntType(cardinality=(return_alignment,))),
                    ),
                ),
            ),
        ),
        cardinality=(customer_alignment, order_alignment),
    )


def test_nested_projection_field_fit_absorbs_shared_outer_prefix(parser: Parser) -> None:
    catalog, customer_alignment, order_alignment, return_alignment = (
        _customer_orders_returns_catalog()
    )
    assert _annotate(
        parser,
        "customers.orders{order_id, return_ids: customers.returns.return_id}",
        catalog,
    ) == StructType(
        fields=(
            FieldDef("order_id", IntType()),
            FieldDef("return_ids", IntType(cardinality=(return_alignment,))),
        ),
        cardinality=(customer_alignment, order_alignment),
    )


def test_projection_reports_overlapping_cardinality_suffix_as_annotation_error(
    annotation_error_matches_snapshot: AnnotationErrorChecker,
) -> None:
    catalog = _overlapping_suffix_catalog()
    assert annotation_error_matches_snapshot(
        "customers.orders.items{x: customers.returns.lines.id}", catalog
    )


def test_struct_literal_reports_overlapping_cardinality_suffix_as_annotation_error(
    annotation_error_matches_snapshot: AnnotationErrorChecker,
) -> None:
    catalog = _overlapping_suffix_catalog()
    assert annotation_error_matches_snapshot(
        "customers.orders.items{wrapped: {x: customers.returns.lines.id}}", catalog
    )
