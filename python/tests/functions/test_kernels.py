"""Scalar signatures, and how values compare in order and for equality:
a struct field by field."""

import pytest

from nql.functions.default_catalog import SCALAR_FUNCTIONS
from nql.functions.kernels import (
    ScalarSignature,
    compare_for_equality,
    compare_in_order,
    sort_key,
)
from nql.types.default_catalog import INT, TEXT, TYPE_CATALOG
from nql.types.element import FieldDef, StructType
from nql.types.type import NqlType
from nql.values import ErrorValue, Value

_INT = NqlType(INT, optional=False)


def _add(a: Value, b: Value) -> Value:
    return None


def test_a_scalar_signature_names_each_parameter() -> None:
    with pytest.raises(AssertionError, match="parameter names"):
        ScalarSignature(
            declared_by=SCALAR_FUNCTIONS["+"],
            parameters=(_INT, _INT),
            result=_INT,
            apply=_add,
            parameter_names=("left",),
        )


def test_a_scalar_signature_names_each_parameter_once() -> None:
    with pytest.raises(AssertionError, match="repeat a name"):
        ScalarSignature(
            declared_by=SCALAR_FUNCTIONS["+"],
            parameters=(_INT, _INT),
            result=_INT,
            apply=_add,
            parameter_names=("left", "left"),
        )


_ERROR = ErrorValue("e")
_OTHER = ErrorValue("other")


def _struct(**fields: NqlType) -> NqlType:
    return NqlType(
        StructType(fields=tuple(FieldDef(name, t) for name, t in fields.items())),
        optional=False,
    )


_OPTIONAL_INT = NqlType(INT, optional=True)
# `{a: int?, s: {x: int?, t: text}?}`
_NESTED = _struct(
    a=_OPTIONAL_INT,
    s=NqlType(_struct(x=_OPTIONAL_INT, t=NqlType(TEXT, optional=False)).kind, optional=True),
)


def test_the_first_field_that_is_not_equal_decides_the_order() -> None:
    compare = compare_in_order(_NESTED, TYPE_CATALOG)
    assert compare({"a": 1, "s": {"x": 2, "t": "b"}}, {"a": 1, "s": {"x": 2, "t": "a"}}) == 1
    assert compare({"a": 1, "s": {"x": 2, "t": "a"}}, {"a": 1, "s": {"x": 2, "t": "a"}}) == 0
    assert compare({"a": 0, "s": None}, {"a": 1, "s": {"x": 2, "t": "a"}}) == -1


def test_a_null_or_error_field_reached_first_gives_null_or_the_error() -> None:
    compare = compare_in_order(_NESTED, TYPE_CATALOG)
    assert compare({"a": 1, "s": None}, {"a": 1, "s": {"x": 2, "t": "a"}}) is None
    assert compare({"a": None, "s": None}, {"a": None, "s": None}) is None
    assert compare({"a": _ERROR, "s": None}, {"a": None, "s": None}) == _ERROR
    assert compare({"a": None, "s": None}, {"a": _ERROR, "s": None}) == _ERROR
    assert compare({"a": _ERROR, "s": None}, {"a": _OTHER, "s": None}) == _ERROR


def test_a_field_that_differs_decides_equality_wherever_it_is() -> None:
    compare = compare_for_equality(_NESTED, TYPE_CATALOG)
    assert (
        compare({"a": _ERROR, "s": {"x": 1, "t": "a"}}, {"a": 1, "s": {"x": 1, "t": "b"}}) is False
    )
    assert compare({"a": _ERROR, "s": None}, {"a": 1, "s": None}) == _ERROR
    assert compare({"a": None, "s": {"x": 1, "t": "a"}}, {"a": 1, "s": {"x": 1, "t": "a"}}) is None
    assert compare({"a": None, "s": _ERROR}, {"a": 1, "s": None}) == _ERROR
    assert compare({"a": 1, "s": {"x": 1, "t": "a"}}, {"a": 1, "s": {"x": 1, "t": "a"}}) is True


def test_a_sort_key_puts_null_after_every_present_value_at_every_level() -> None:
    key = sort_key(_NESTED, TYPE_CATALOG)
    values: list[Value] = [
        None,
        {"a": None, "s": None},
        {"a": 1, "s": None},
        {"a": 1, "s": {"x": None, "t": "a"}},
        {"a": 1, "s": {"x": 2, "t": "b"}},
        {"a": 1, "s": {"x": 2, "t": "a"}},
    ]
    assert sorted(values, key=key) == [
        {"a": 1, "s": {"x": 2, "t": "a"}},
        {"a": 1, "s": {"x": 2, "t": "b"}},
        {"a": 1, "s": {"x": None, "t": "a"}},
        {"a": 1, "s": None},
        {"a": None, "s": None},
        None,
    ]
