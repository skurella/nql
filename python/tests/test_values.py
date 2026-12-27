import pytest

from nql.types.default_catalog import INT, TEXT
from nql.types.element import BOOL
from nql.values import ErrorValue, ListKind, TypeValue, Value, first_error, to_json_value


def test_a_type_value_reads_as_a_query_writes_it() -> None:
    assert str(TypeValue(INT, optional=False)) == "int"
    assert str(TypeValue(BOOL, optional=True)) == "bool?"
    assert str(TypeValue(ListKind(TypeValue(INT, optional=False)), optional=False)) == "list(int)"
    assert str(TypeValue(ListKind(TypeValue(INT, optional=True)), optional=True)) == "list(int?)?"
    nested = TypeValue(ListKind(TypeValue(TEXT, optional=False)), optional=False)
    assert str(TypeValue(ListKind(nested), optional=False)) == "list(list(text))"


@pytest.mark.parametrize(
    ("value", "expected"),
    [
        (3, 3),
        ("int", "int"),
        (None, None),
        (TypeValue(INT, optional=True), "int?"),
        (TypeValue(ListKind(TypeValue(INT, optional=True)), optional=True), "list(int?)?"),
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


def test_first_error_enters_max_depth_levels_of_lists_and_structs() -> None:
    error = ErrorValue("division by zero")
    value: Value = [[], None, [1, {"f": error}]]
    assert first_error(value) is error
    assert first_error(value, max_depth=3) is error
    assert first_error(value, max_depth=2) is None
    assert first_error(error, max_depth=0) is error
    assert first_error([error], max_depth=0) is None
