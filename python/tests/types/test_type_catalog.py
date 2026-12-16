import pytest

from nql.types.catalog import CatalogLiteralForm, Comparison, Conversion, TypeCatalog
from nql.types.default_catalog import FLOAT, INT, TEXT, TYPE_CATALOG, DefaultTypeCatalog
from nql.types.element import BOOL, TYPE, PrimitiveType, StructType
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
    return DefaultTypeCatalog(primitives=primitives, conversions=conversions, comparisons=())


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


def test_bool_is_ordered_and_type_has_no_comparison() -> None:
    bool_comparison = TYPE_CATALOG.comparison(BOOL)
    assert bool_comparison is not None
    assert bool_comparison.ordered
    assert TYPE_CATALOG.comparison(TYPE) is None


def test_the_default_type_catalog_orders_each_primitive() -> None:
    for primitive in TYPE_CATALOG.primitives:
        comparison = TYPE_CATALOG.comparison(primitive)
        assert comparison is not None
        assert comparison.ordered


def test_a_primitive_may_have_equality_without_an_order() -> None:
    point = PrimitiveType("point")
    type_catalog = DefaultTypeCatalog(
        primitives=(point,),
        conversions=(),
        comparisons=(Comparison(point, _identity, ordered=False),),
    )
    comparison = type_catalog.comparison(point)
    assert comparison is not None
    assert not comparison.ordered


def test_a_primitive_without_a_comparison_has_none() -> None:
    assert catalog(INT).comparison(INT) is None


def test_a_comparison_is_of_a_declared_primitive() -> None:
    with pytest.raises(AssertionError, match="comparison of float is not declared"):
        DefaultTypeCatalog(
            primitives=(INT,),
            conversions=(),
            comparisons=(Comparison(FLOAT, _identity, ordered=True),),
        )


def test_a_comparison_is_declared_once() -> None:
    with pytest.raises(AssertionError, match="a comparison is declared twice"):
        DefaultTypeCatalog(
            primitives=(INT,),
            conversions=(),
            comparisons=(
                Comparison(INT, _identity, ordered=True),
                Comparison(INT, _identity, ordered=False),
            ),
        )
