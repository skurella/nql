"""The plan text's notation for optional types."""

import pytest

from nql.planner import lqp
from nql.planner.lqp.builder import Builder
from nql.planner.lqp.format import TypeFormatter, format_lqp
from nql.planner.parser import Parser
from nql.types.cardinality import Axis
from nql.types.catalog import Conversion
from nql.types.default_catalog import FLOAT, INT
from nql.types.element import FieldDef, StructType
from nql.types.type import NqlType, wrap
from nql.values import Value
from tests.catalogs import build_optional_catalog, table_alignment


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
    nql_type = wrap(NqlType(INT, optional=element_optional), cardinality)
    assert TypeFormatter().format(nql_type) == text


def test_struct_fields_mark_their_own_optional_levels() -> None:
    field = wrap(NqlType(INT, optional=True), (Axis(table_alignment(), optional=True),))
    struct = NqlType(StructType(fields=(FieldDef("a", field),)), optional=True)
    assert TypeFormatter().format(struct) == "{a: int? @ (A?,)}?"


def test_alignments_are_named_outermost_first_then_by_field() -> None:
    def ints_list() -> NqlType:
        return wrap(NqlType(INT, optional=False), (Axis(table_alignment(), optional=False),))

    def struct_list(**fields: NqlType) -> NqlType:
        struct = StructType(fields=tuple(FieldDef(name, t) for name, t in fields.items()))
        return wrap(NqlType(struct, optional=False), (Axis(table_alignment(), optional=False),))

    nested = struct_list(a=struct_list(b=ints_list()), c=ints_list())
    assert TypeFormatter().format(nested) == "{a: {b: int @ (C,)} @ (B,), c: int @ (D,)} @ (A,)"


def test_a_cast_without_a_conversion_shows_its_target(parser: Parser) -> None:
    root = Builder(build_optional_catalog()).build(parser.parse("r5!"))
    assert "cast %0 to struct{f: int}" in format_lqp(root)


def _to_int(value: Value) -> Value:
    assert type(value) is float
    return int(value)


def test_a_cast_if_prints_a_question_mark_after_cast() -> None:
    outer = Axis(table_alignment(), optional=False)
    inner = Axis(table_alignment(), optional=False)
    conversion = Conversion(FLOAT, INT, implicit=False, apply=_to_int)

    # At depth 1 of two axes, the target is the inner list.
    lists = lqp.ScanNode(output_type=wrap(NqlType(FLOAT, optional=False), (outer, inner)), key="xs")
    at_list = lqp.CastNode(
        output_type=wrap(
            NqlType(INT, optional=False), (outer, Axis(inner.alignment, optional=True))
        ),
        operand=lists,
        conversion=conversion,
        cast_if=True,
        depth=1,
    )
    assert "cast? %0 to list(int)? :" in format_lqp(at_list)

    # At the element of one axis, the target is the element.
    elements = lqp.ScanNode(output_type=wrap(NqlType(FLOAT, optional=False), (outer,)), key="ys")
    at_element = lqp.CastNode(
        output_type=wrap(NqlType(INT, optional=True), (outer,)),
        operand=elements,
        conversion=conversion,
        cast_if=True,
        depth=1,
    )
    assert "cast? %0 to int? :" in format_lqp(at_element)
