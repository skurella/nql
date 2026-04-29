import pytest

from nql.catalog import SchemaCatalog
from nql.errors import AnnotationError
from nql.planner import ast
from nql.planner.annotator import Annotator
from nql.planner.parser import Parser
from nql.types import BoolType, FieldDef, FloatType, IntType, StructType, TextType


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


def test_duplicate_field_raises(parser: Parser) -> None:
    with pytest.raises(AnnotationError, match="x"):
        annotate(parser.parse("{x: 1, x: 2}"))


def test_field_access_annotates_scalar(parser: Parser) -> None:
    assert _type_of(parser, "{x: 1}.x") == IntType()


def test_field_access_annotates_nested(parser: Parser) -> None:
    assert _type_of(parser, "{a: {b: 2}}.a.b") == IntType()


def test_field_access_unknown_field_raises(parser: Parser) -> None:
    with pytest.raises(AnnotationError, match="y"):
        annotate(parser.parse("{x: 1}.y"))


def test_field_access_on_non_struct_raises(parser: Parser) -> None:
    with pytest.raises(AnnotationError):
        annotate(parser.parse("{x: 1}.x.z"))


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
def test_binary_expr_type_error(parser: Parser, source: str) -> None:
    with pytest.raises(AnnotationError):
        annotate(parser.parse(source))


@pytest.mark.parametrize("source,expected_type", [("-1", IntType()), ("-1.0", FloatType())])
def test_unary_neg_type(parser: Parser, source: str, expected_type: object) -> None:
    assert _type_of(parser, source) == expected_type


def test_unary_neg_type_error(parser: Parser) -> None:
    with pytest.raises(AnnotationError):
        annotate(parser.parse('-"x"'))


# --- Field refs & projections -----------------------------------------------


def test_name_ref_without_scope_raises(parser: Parser) -> None:
    with pytest.raises(AnnotationError, match="x"):
        annotate(parser.parse("x"))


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


def test_struct_forward_reference_raises(parser: Parser) -> None:
    with pytest.raises(AnnotationError, match="a"):
        annotate(parser.parse("{b: a, a: 1}"))


def test_projection_sequential_scoping_works(parser: Parser) -> None:
    annotate(parser.parse("{x: 1}{a: 1, b: a}"))


def test_projection_forward_reference_raises(parser: Parser) -> None:
    with pytest.raises(AnnotationError):
        annotate(parser.parse("{x: 1}{b: c, c: 1}"))


def test_walk_frame_across_nested_struct(parser: Parser) -> None:
    annotate(parser.parse("{a: 1, b: {c: a}}"))


def test_projection_on_non_struct_raises(parser: Parser) -> None:
    with pytest.raises(AnnotationError):
        annotate(parser.parse("42{x}"))


def test_projection_unknown_bare_field_raises(parser: Parser) -> None:
    with pytest.raises(AnnotationError, match="y"):
        annotate(parser.parse("{x: 1}{y}"))


def test_projection_duplicate_computed_raises(parser: Parser) -> None:
    with pytest.raises(AnnotationError):
        annotate(parser.parse("{x: 1}{x: 1, x: 2}"))


def test_projection_bare_field_is_structural(parser: Parser) -> None:
    # z exists via walk-frame in inner struct, but BareField requires input_frame hit
    with pytest.raises(AnnotationError):
        annotate(parser.parse("{x: 1, y: {z: 2}}{z}"))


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


def test_computed_after_star_raises_duplicate(parser: Parser) -> None:
    with pytest.raises(AnnotationError):
        annotate(parser.parse("{x: 1, y: 2}{*, x: 99}"))


def test_projection_duplicate_bare_raises(parser: Parser) -> None:
    with pytest.raises(AnnotationError):
        annotate(parser.parse("{x: 1}{x, x}"))


@pytest.mark.parametrize(
    "source",
    [
        "{a: 1}{}{b: a}",
        "{x: 1}{a: x + 1}{b: x}",
    ],
)
def test_walk_frame_does_not_cross_projection_boundary(parser: Parser, source: str) -> None:
    with pytest.raises(AnnotationError):
        annotate(parser.parse(source))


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
