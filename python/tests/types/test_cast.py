"""`cast_to`: the type and conversion that a cast from one type to another gives."""

import pytest

from nql.types.cardinality import Alignment, Minted
from nql.types.cast import cast_to
from nql.types.default_catalog import FLOAT, INT, TEXT, TYPE_CATALOG
from nql.types.element import FieldDef, ListType, PrimitiveType, StructType
from nql.types.type import NqlType
from nql.values import ListKind, TypeValue

_A = Alignment(Minted.LITERAL)
_B = Alignment(Minted.ROWS)

_INT_TO_FLOAT = TYPE_CATALOG.conversion(INT, FLOAT)


def _value(primitive: PrimitiveType, *, optional: bool = False) -> NqlType:
    return NqlType(primitive, optional=optional)


def _list(alignment: Alignment, item: NqlType, *, optional: bool = False) -> NqlType:
    return NqlType(ListType(alignment, item), optional=optional)


def _to(primitive: PrimitiveType, *, optional: bool = False) -> TypeValue:
    return TypeValue(primitive, optional=optional)


def _to_list(item: TypeValue, *, optional: bool = False) -> TypeValue:
    return TypeValue(ListKind(item), optional=optional)


def test_the_same_primitive_needs_no_conversion() -> None:
    assert cast_to(_value(TEXT), _to(TEXT), TYPE_CATALOG) == (_value(TEXT), None)


def test_int_converts_to_float() -> None:
    assert _INT_TO_FLOAT is not None
    assert cast_to(_value(INT), _to(FLOAT), TYPE_CATALOG) == (_value(FLOAT), _INT_TO_FLOAT)


def test_a_list_keeps_its_alignment() -> None:
    assert cast_to(_list(_A, _value(INT)), _to_list(_to(FLOAT)), TYPE_CATALOG) == (
        _list(_A, _value(FLOAT)),
        _INT_TO_FLOAT,
    )


def test_a_nested_list_keeps_its_alignments() -> None:
    value = _list(_A, _list(_B, _value(INT)))
    assert cast_to(value, _to_list(_to_list(_to(INT))), TYPE_CATALOG) == (value, None)


@pytest.mark.parametrize("list_optional", [False, True])
@pytest.mark.parametrize("item_optional", [False, True])
def test_optional_levels_are_those_of_the_target(list_optional: bool, item_optional: bool) -> None:
    value = _list(_A, _value(INT, optional=not item_optional), optional=not list_optional)
    to = _to_list(_to(INT, optional=item_optional), optional=list_optional)
    output = _list(_A, _value(INT, optional=item_optional), optional=list_optional)
    assert cast_to(value, to, TYPE_CATALOG) == (output, None)


@pytest.mark.parametrize(
    ("value", "to"),
    [
        (_value(FLOAT), _to(TEXT)),
        (_list(_A, _value(TEXT)), _to_list(_to(INT))),
        (_value(INT), _to_list(_to(INT))),
        (_list(_A, _value(INT)), _to(INT)),
        (_list(_A, _list(_B, _value(INT))), _to_list(_to(INT))),
        (_list(_A, _value(INT)), _to_list(_to_list(_to(INT)))),
        (NqlType(StructType(fields=(FieldDef("a", _value(INT)),)), optional=False), _to(INT)),
    ],
    ids=[
        "no conversion",
        "no conversion of items",
        "value to list",
        "list to value",
        "fewer levels",
        "more levels",
        "struct",
    ],
)
def test_no_cast(value: NqlType, to: TypeValue) -> None:
    assert cast_to(value, to, TYPE_CATALOG) is None
