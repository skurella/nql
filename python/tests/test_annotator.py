import pytest

from nql.errors import AnnotationError
from nql.planner.annotator import annotate
from nql.planner.parser import Parser
from nql.types import BoolType, FieldDef, FloatType, IntType, StructType, TextType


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
    node = parser.parse(source)
    annotate(node)
    assert node.output_type == expected_type


def test_empty_struct_annotates(parser: Parser) -> None:
    node = parser.parse("{}")
    annotate(node)
    assert node.output_type == StructType(fields=())


def test_struct_annotates_field_types(parser: Parser) -> None:
    node = parser.parse('{name: "Alice", age: 42}')
    annotate(node)
    assert node.output_type == StructType(
        fields=(FieldDef("name", TextType()), FieldDef("age", IntType()))
    )


def test_nested_struct_annotates(parser: Parser) -> None:
    node = parser.parse("{point: {x: 1, y: 2}}")
    annotate(node)
    inner = StructType(fields=(FieldDef("x", IntType()), FieldDef("y", IntType())))
    assert node.output_type == StructType(fields=(FieldDef("point", inner),))


def test_duplicate_field_raises(parser: Parser) -> None:
    node = parser.parse("{x: 1, x: 2}")
    with pytest.raises(AnnotationError, match="x"):
        annotate(node)


def test_field_access_annotates_scalar(parser: Parser) -> None:
    node = parser.parse("{x: 1}.x")
    annotate(node)
    assert node.output_type == IntType()


def test_field_access_annotates_nested(parser: Parser) -> None:
    node = parser.parse("{a: {b: 2}}.a.b")
    annotate(node)
    assert node.output_type == IntType()


def test_field_access_unknown_field_raises(parser: Parser) -> None:
    node = parser.parse("{x: 1}.y")
    with pytest.raises(AnnotationError, match="y"):
        annotate(node)


def test_field_access_on_non_struct_raises(parser: Parser) -> None:
    node = parser.parse("{x: 1}.x.z")
    with pytest.raises(AnnotationError):
        annotate(node)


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
    node = parser.parse(source)
    annotate(node)
    assert node.output_type == expected_type


@pytest.mark.parametrize("source", ['"x" + 1', "true + 1", '"a" * 2'])
def test_binary_expr_type_error(parser: Parser, source: str) -> None:
    node = parser.parse(source)
    with pytest.raises(AnnotationError):
        annotate(node)


@pytest.mark.parametrize("source,expected_type", [("-1", IntType()), ("-1.0", FloatType())])
def test_unary_neg_type(parser: Parser, source: str, expected_type: object) -> None:
    node = parser.parse(source)
    annotate(node)
    assert node.output_type == expected_type


def test_unary_neg_type_error(parser: Parser) -> None:
    node = parser.parse('-"x"')
    with pytest.raises(AnnotationError):
        annotate(node)
