from nql.types.cardinality import Axis
from nql.types.default_catalog import INT, TEXT
from nql.types.element import FieldDef, StructType
from nql.types.syntax import type_syntax
from nql.types.type import NqlType, wrap
from nql.values import ListKind, TypeValue
from tests.catalogs import table_alignment


def _axis(*, optional: bool = False) -> Axis:
    return Axis(table_alignment(), optional=optional)


def test_a_primitive_is_its_name_and_an_optional_one_adds_a_question_mark() -> None:
    assert type_syntax(NqlType(INT, optional=False)) == "int"
    assert type_syntax(NqlType(INT, optional=True)) == "int?"


def test_a_list_marks_the_optional_of_the_list_and_of_its_items() -> None:
    assert type_syntax(wrap(NqlType(INT, optional=True), (_axis(optional=True),))) == "list(int?)?"
    assert type_syntax(wrap(NqlType(INT, optional=False), (_axis(), _axis()))) == "list(list(int))"


def test_a_struct_writes_its_fields_in_order() -> None:
    fields = (
        FieldDef("f", NqlType(INT, optional=False)),
        FieldDef("g", wrap(NqlType(TEXT, optional=False), (_axis(),))),
    )
    struct = NqlType(StructType(fields=fields), optional=False)
    assert type_syntax(struct) == "struct(f: int, g: list(text))"


def test_an_optional_list_of_optional_structs_with_a_list_field() -> None:
    fields = (
        FieldDef("f", NqlType(INT, optional=True)),
        FieldDef("g", wrap(NqlType(TEXT, optional=False), (_axis(optional=True),))),
    )
    struct = NqlType(StructType(fields=fields), optional=True)
    written = type_syntax(wrap(struct, (_axis(optional=True),)))
    assert written == "list(struct(f: int?, g: list(text)?)?)?"


def test_a_type_value_and_the_type_it_stands_for_are_written_alike() -> None:
    type_value = TypeValue(ListKind(TypeValue(INT, optional=True)), optional=True)
    nql_type = wrap(NqlType(INT, optional=True), (_axis(optional=True),))
    assert str(type_value) == type_syntax(nql_type)
