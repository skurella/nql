import pytest

from nql import types
from nql.type_syntax import parse_type, render_type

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


def test_parse_scalar() -> None:
    assert parse_type("int") == types.IntType()


def test_parse_struct_fields() -> None:
    assert parse_type("struct(name: text, age: int)") == types.StructType(
        fields=(
            types.FieldDef("name", types.TextType()),
            types.FieldDef("age", types.IntType()),
        )
    )


def test_parse_array_adds_one_axis() -> None:
    parsed = parse_type("int[]")
    assert isinstance(parsed, types.IntType)
    assert len(parsed.cardinality) == 1


def test_parse_nested_array_adds_two_axes() -> None:
    parsed = parse_type("int[][]")
    assert len(parsed.cardinality) == 2


def test_parse_table_is_struct_with_cardinality() -> None:
    table = parse_type("struct(name: text)[]")
    assert isinstance(table, types.StructType)
    assert len(table.cardinality) == 1
    # Inner fields carry no cardinality of their own.
    assert table.fields[0].field_type == types.TextType()


def test_each_bracket_mints_a_distinct_alignment() -> None:
    table = parse_type("struct(rows: struct(x: int)[])[]")
    assert isinstance(table, types.StructType)
    rows_field = table.fields[0].field_type
    assert isinstance(rows_field, types.StructType)
    (outer_axis,) = table.cardinality
    (inner_axis,) = rows_field.cardinality
    assert outer_axis is not inner_axis


def test_render_hides_alignment_identity() -> None:
    alignment = types.Alignment()
    table = types.StructType(
        fields=(types.FieldDef("name", types.TextType()),),
        cardinality=(alignment,),
    )
    assert render_type(table) == "struct(name: text)[]"


def test_whitespace_is_insignificant() -> None:
    # Compared via render_type: two parsed tables hold distinct fresh
    # Alignments, so they are structurally — not referentially — equal.
    assert render_type(parse_type("struct( name : text , age : int )[]")) == render_type(
        parse_type("struct(name: text, age: int)[]")
    )


def test_unknown_scalar_is_rejected() -> None:
    with pytest.raises(ValueError, match="unknown type 'date'"):
        parse_type("date")
