import math

import pytest

from nql.errors import ExecutionError
from nql.types.catalog import CatalogLiteralForm, Conversion, TypeCatalog
from nql.types.default_catalog import FLOAT, INT, TEXT, TYPE_CATALOG, DefaultTypeCatalog
from nql.types.element import BOOL, PrimitiveType, StructType
from nql.types.type import NqlType
from nql.values import Scalar, Value


def test_the_default_type_catalog_declares_the_four_primitives() -> None:
    assert [primitive.name for primitive in TYPE_CATALOG.primitives] == [
        "int",
        "float",
        "text",
        "timestamp",
    ]


def test_the_default_type_catalog_declares_int_to_float_implicit() -> None:
    conversion = TYPE_CATALOG.implicit_conversion(INT, FLOAT)
    assert conversion is not None
    assert conversion is TYPE_CATALOG.conversion(INT, FLOAT)
    assert conversion.apply(9007199254740993) == 9007199254740992.0


def test_int_to_float_overflows_beyond_the_range_of_a_float() -> None:
    conversion = TYPE_CATALOG.conversion(INT, FLOAT)
    assert conversion is not None
    with pytest.raises(OverflowError):
        conversion.apply(10**400)


@pytest.mark.parametrize(
    ("source", "target"),
    [
        (FLOAT, INT),
        (INT, TEXT),
        (INT, INT),
        (StructType(fields=()), FLOAT),
        (INT, StructType(fields=())),
    ],
)
def test_no_other_implicit_conversion(
    source: PrimitiveType | StructType, target: PrimitiveType | StructType
) -> None:
    assert TYPE_CATALOG.implicit_conversion(source, target) is None


def _identity(value: Value) -> Value:
    return value


def catalog(*primitives: PrimitiveType, conversions: tuple[Conversion, ...] = ()) -> TypeCatalog:
    return DefaultTypeCatalog(primitives=primitives, conversions=conversions)


def test_a_name_is_declared_once() -> None:
    with pytest.raises(AssertionError, match="declared twice"):
        catalog(INT, FLOAT, TEXT, PrimitiveType("int"))


@pytest.mark.parametrize("name", ["bool", "struct", "list"])
def test_the_language_s_names_are_reserved(name: str) -> None:
    with pytest.raises(AssertionError, match="reserved"):
        catalog(INT, FLOAT, TEXT, PrimitiveType(name))


@pytest.mark.parametrize(
    ("form", "value", "primitive"),
    [("int", 3, INT), ("float", 3.0, FLOAT), ("text", "three", TEXT)],
)
def test_a_literal_takes_its_form_s_type_and_keeps_its_value(
    form: CatalogLiteralForm, value: Scalar, primitive: PrimitiveType
) -> None:
    assert TYPE_CATALOG.literal(form, value) == (NqlType(primitive, optional=False), value)


def test_a_conversion_is_between_declared_primitives() -> None:
    decimal = PrimitiveType("decimal")
    with pytest.raises(AssertionError, match="conversion end decimal is not declared"):
        catalog(
            INT,
            FLOAT,
            TEXT,
            conversions=(Conversion(INT, decimal, implicit=True, apply=_identity),),
        )


def test_a_conversion_may_end_at_bool() -> None:
    conversion = Conversion(TEXT, BOOL, implicit=False, apply=_identity)
    type_catalog = catalog(INT, FLOAT, TEXT, conversions=(conversion,))
    assert type_catalog.conversion(TEXT, BOOL) is conversion
    assert type_catalog.implicit_conversion(TEXT, BOOL) is None


def test_a_conversion_is_declared_once() -> None:
    conversion = Conversion(INT, FLOAT, implicit=True, apply=_identity)
    with pytest.raises(AssertionError, match="conversion is declared twice"):
        catalog(INT, FLOAT, TEXT, conversions=(conversion, conversion))


def test_a_conversion_is_not_to_itself() -> None:
    with pytest.raises(AssertionError, match="conversion of int to itself"):
        Conversion(INT, INT, implicit=True, apply=_identity)


def test_float_to_int_converts_a_float_without_a_fraction() -> None:
    conversion = TYPE_CATALOG.conversion(FLOAT, INT)
    assert conversion is not None
    assert not conversion.implicit
    assert conversion.apply(2.0) == 2
    assert conversion.apply(-3.0) == -3
    assert conversion.apply(9007199254740992.0) == 9007199254740992


@pytest.mark.parametrize(
    ("value", "message"),
    [
        (0.5, "cannot cast 0.5 to int"),
        (-2.25, "cannot cast -2.25 to int"),
        (math.inf, "cannot cast inf to int"),
        (-math.inf, "cannot cast -inf to int"),
        (math.nan, "cannot cast nan to int"),
    ],
)
def test_float_to_int_fails_where_the_float_is_not_an_int(value: float, message: str) -> None:
    conversion = TYPE_CATALOG.conversion(FLOAT, INT)
    assert conversion is not None
    with pytest.raises(ExecutionError, match=message):
        conversion.apply(value)


def test_int_to_text_writes_decimal_digits() -> None:
    conversion = TYPE_CATALOG.conversion(INT, TEXT)
    assert conversion is not None
    assert not conversion.implicit
    assert [conversion.apply(value) for value in (0, 7, -7, 10**20)] == [
        "0",
        "7",
        "-7",
        "100000000000000000000",
    ]


def test_bool_to_text_writes_true_or_false() -> None:
    conversion = TYPE_CATALOG.conversion(BOOL, TEXT)
    assert conversion is not None
    assert not conversion.implicit
    assert conversion.apply(True) == "true"
    assert conversion.apply(False) == "false"
