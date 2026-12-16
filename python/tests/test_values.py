import pytest

from nql.types.default_catalog import INT, TEXT
from nql.types.element import BOOL
from nql.values import ErrorValue, ListKind, StructKind, TypeValue, Value, to_json_value


def test_a_type_value_reads_as_a_query_writes_it() -> None:
    assert str(TypeValue(INT, optional=False)) == "int"
    assert str(TypeValue(BOOL, optional=True)) == "bool?"
    assert str(TypeValue(ListKind(TypeValue(INT, optional=False)), optional=False)) == "list(int)"
    assert str(TypeValue(ListKind(TypeValue(INT, optional=True)), optional=True)) == "list(int?)?"
    nested = TypeValue(ListKind(TypeValue(TEXT, optional=False)), optional=False)
    assert str(TypeValue(ListKind(nested), optional=False)) == "list(list(text))"


def test_a_struct_type_value_reads_as_a_query_writes_it() -> None:
    text = TypeValue(TEXT, optional=False)
    mark = TypeValue(INT, optional=False)
    assert str(TypeValue(StructKind((("name", text), ("mark", mark))), optional=False)) == (
        "struct(name: text, mark: int)"
    )
    assert str(TypeValue(StructKind(()), optional=False)) == "struct()"
    inner = TypeValue(StructKind((("b", TypeValue(TEXT, optional=True)),)), optional=False)
    outer = TypeValue(
        StructKind((("a", TypeValue(ListKind(inner), optional=True)),)), optional=True
    )
    assert str(outer) == "struct(a: list(struct(b: text?))?)?"


@pytest.mark.parametrize(
    ("value", "expected"),
    [
        (3, 3),
        ("int", "int"),
        (None, None),
        (TypeValue(INT, optional=True), "int?"),
        (TypeValue(ListKind(TypeValue(INT, optional=True)), optional=True), "list(int?)?"),
        (
            TypeValue(StructKind((("a", TypeValue(INT, optional=False)),)), optional=True),
            "struct(a: int)?",
        ),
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
