import pytest

from nql import types
from nql.errors import AnnotationError
from nql.type_syntax import ArrayShape, ScalarShape, StructShape, render_type
from tests.type_strings import lower, parse_type

# Canonical type strings. The core invariant is the string round-trip:
# `render_type(parse_type(s)) == s` for every canonical form below.
CANONICAL_TYPES = [
    "int",
    "text",
    "float",
    "bool",
    "timestamp",
    "int[]",
    "text[][]",
    "struct()",
    "struct(name: text)",
    "struct(name: text, age: int)",
    "struct(name: text, age: int)[]",
    "struct(point: struct(x: int, y: int))",
    "struct(orders: struct(total: float)[])[]",
    "float[][]",
]


@pytest.mark.parametrize("text", CANONICAL_TYPES)
def test_round_trip_render_of_parse_is_identity(text: str) -> None:
    assert render_type(parse_type(text)) == text


def test_parse_scalar_is_a_shape() -> None:
    assert parse_type("int") == ScalarShape(types.IntType)


def test_parse_struct_fields() -> None:
    assert parse_type("struct(name: text, age: int)") == StructShape(
        (("name", ScalarShape(types.TextType)), ("age", ScalarShape(types.IntType)))
    )


def test_parse_array_wraps() -> None:
    assert parse_type("int[]") == ArrayShape(ScalarShape(types.IntType))
    assert parse_type("int[][]") == ArrayShape(ArrayShape(ScalarShape(types.IntType)))


def test_parse_is_alignment_free_and_compares_equal() -> None:
    # Two independently parsed tables are *equal* — no alignment identity to
    # diverge on. (The old NqlType representation could never be ==.)
    assert parse_type("struct(name: text)[]") == parse_type("struct(name: text)[]")


# --- lower ------------------------------------------------------------------


def test_lower_table_mints_cardinality() -> None:
    table = lower(parse_type("struct(name: text)[]"))
    assert isinstance(table, types.StructType)
    assert len(table.cardinality) == 1
    # Inner fields are relative — no cardinality of their own.
    assert table.fields[0].field_type == types.TextType()


def test_lower_nested_array_mints_two_distinct_axes() -> None:
    table = lower(parse_type("struct(rows: struct(x: int)[])[]"))
    assert isinstance(table, types.StructType)
    rows = table.fields[0].field_type
    assert isinstance(rows, types.StructType)
    (outer,) = table.cardinality
    (inner,) = rows.cardinality
    assert outer is not inner


# --- errors -----------------------------------------------------------------


def test_unknown_scalar_is_rejected() -> None:
    # `date` is not a built-in scalar and binds nothing in scope: the same
    # error the real pipeline raises for any unbound name.
    with pytest.raises(AnnotationError, match="name 'date' not in scope"):
        parse_type("date")


def test_non_type_expression_is_rejected() -> None:
    # `1 + 2` is valid NQL — it just evaluates to a number, not a type.
    with pytest.raises(AssertionError, match="not a type expression"):
        parse_type("1 + 2")


def test_duplicate_struct_field_is_rejected() -> None:
    with pytest.raises(AnnotationError, match="duplicate field 'a'"):
        parse_type("struct(a: int, a: text)")


def test_whitespace_is_insignificant() -> None:
    assert parse_type("struct( name : text , age : int )[]") == parse_type(
        "struct(name: text, age: int)[]"
    )


# --- the `struct` keyword stays contextual ----------------------------------


def test_struct_is_not_reserved_as_a_field_name() -> None:
    # A field literally named `struct` must still parse as a struct literal.
    expected = StructShape((("struct", ScalarShape(types.IntType)),))
    assert parse_type("struct(struct: int)") == expected
