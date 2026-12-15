import pytest

from nql.types.default_catalog import INT, TEXT
from nql.types.element import BOOL
from nql.values import ErrorValue, TypeValue, Value, to_json_value


def test_a_type_value_reads_as_a_query_writes_it() -> None:
    assert str(TypeValue(INT, optional=False)) == "int"
    assert str(TypeValue(BOOL, optional=True)) == "bool?"


@pytest.mark.parametrize(
    ("value", "expected"),
    [
        (3, 3),
        ("int", "int"),
        (None, None),
        (TypeValue(INT, optional=True), "int?"),
        (
            {"t": TypeValue(TEXT, optional=False), "xs": [TypeValue(INT, optional=False), None]},
            {"t": "text", "xs": ["int", None]},
        ),
    ],
)
def test_to_json_value_gives_each_type_as_its_text(value: Value, expected: object) -> None:
    assert to_json_value(value) == expected


def test_an_error_value_has_no_json_form() -> None:
    with pytest.raises(AssertionError, match="no JSON form"):
        to_json_value(ErrorValue("division by zero"))
