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
