import pytest

from nql.types import NqlType, PrimitiveType
from nql.types.catalog import CatalogLiteralForm, TypeCatalog
from nql.types.default_catalog import FLOAT, INT, TEXT, TYPE_CATALOG
from nql.values import Scalar


def test_the_default_type_catalog_declares_the_four_primitives() -> None:
    assert [primitive.name for primitive in TYPE_CATALOG.primitives] == [
        "int",
        "float",
        "text",
        "timestamp",
    ]


def catalog(*primitives: PrimitiveType) -> TypeCatalog:
    return TypeCatalog(
        primitives=primitives, int_literal=INT, float_literal=FLOAT, string_literal=TEXT
    )


def test_a_name_is_declared_once() -> None:
    with pytest.raises(AssertionError, match="declared twice"):
        catalog(INT, FLOAT, TEXT, PrimitiveType("int"))


@pytest.mark.parametrize("name", ["bool", "struct", "list"])
def test_the_language_s_names_are_reserved(name: str) -> None:
    with pytest.raises(AssertionError, match="reserved"):
        catalog(INT, FLOAT, TEXT, PrimitiveType(name))


def test_a_literal_type_is_declared() -> None:
    with pytest.raises(AssertionError, match="literal type text is not declared"):
        catalog(INT, FLOAT)


@pytest.mark.parametrize(
    ("form", "value", "primitive"),
    [("int", 3, INT), ("float", 3.0, FLOAT), ("string", "three", TEXT)],
)
def test_a_literal_takes_its_form_s_type_and_keeps_its_value(
    form: CatalogLiteralForm, value: Scalar, primitive: PrimitiveType
) -> None:
    assert TYPE_CATALOG.literal(form, value) == (NqlType(primitive, optional=False), value)
