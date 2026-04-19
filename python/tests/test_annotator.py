import pytest

from nql.planner.annotator import annotate
from nql.planner.parser import Parser
from nql.types import BoolType, FloatType, IntType, TextType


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
