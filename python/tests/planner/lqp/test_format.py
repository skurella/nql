"""The plan text's notation for optional types."""

import pytest

from nql.planner.lqp.format import TypeFormatter
from nql.types.cardinality import Axis
from nql.types.default_catalog import INT
from nql.types.element import FieldDef, StructType
from nql.types.type import NqlType, wrap
from tests.catalogs import table_alignment


@pytest.mark.parametrize(
    ("axes", "element_optional", "text"),
    [
        ((), True, "int?"),
        ((False,), True, "int? @ (A,)"),
        ((True,), False, "int @ (A?,)"),
        ((True,), True, "int? @ (A?,)"),
        ((False, True), False, "int @ (A, B?)"),
        ((True, False), False, "int @ (A?, B)"),
    ],
)
def test_optional_levels_are_marked(
    axes: tuple[bool, ...], element_optional: bool, text: str
) -> None:
    cardinality = tuple(Axis(table_alignment(), optional=optional) for optional in axes)
    nql_type = wrap(cardinality, NqlType(INT, optional=element_optional))
    assert TypeFormatter().format(nql_type) == text


def test_struct_fields_mark_their_own_optional_levels() -> None:
    field = wrap((Axis(table_alignment(), optional=True),), NqlType(INT, optional=True))
    struct = NqlType(StructType(fields=(FieldDef("a", field),)), optional=True)
    assert TypeFormatter().format(struct) == "{a: int? @ (A?,)}?"


def test_alignments_are_named_outermost_first_then_by_field() -> None:
    def ints_list() -> NqlType:
        return wrap((Axis(table_alignment(), optional=False),), NqlType(INT, optional=False))

    def struct_list(**fields: NqlType) -> NqlType:
        struct = StructType(fields=tuple(FieldDef(name, t) for name, t in fields.items()))
        return wrap((Axis(table_alignment(), optional=False),), NqlType(struct, optional=False))

    nested = struct_list(a=struct_list(b=ints_list()), c=ints_list())
    assert TypeFormatter().format(nested) == "{a: {b: int @ (C,)} @ (B,), c: int @ (D,)} @ (A,)"
