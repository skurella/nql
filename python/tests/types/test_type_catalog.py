import pytest

from nql.types.catalog import CatalogLiteralForm, TypeCatalog
from nql.types.default_catalog import FLOAT, INT, TEXT, TYPE_CATALOG, DefaultTypeCatalog
from nql.types.element import PrimitiveType
from nql.types.type import NqlType
from nql.values import Scalar


def test_the_default_type_catalog_declares_the_four_primitives() -> None:
    assert [primitive.name for primitive in TYPE_CATALOG.primitives] == [
        "int",
        "float",
        "text",
        "timestamp",
    ]


def catalog(*primitives: PrimitiveType) -> TypeCatalog:
    return DefaultTypeCatalog(primitives=primitives)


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
