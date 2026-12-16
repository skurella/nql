"""The plan text's notation for optional types."""

import pytest

from nql.planner.lqp.builder import Builder
from nql.planner.lqp.format import TypeFormatter, format_lqp
from nql.planner.parser import Parser
from nql.types.cardinality import Axis
from nql.types.default_catalog import INT
from nql.types.element import FieldDef, StructType
from nql.types.type import NqlType, wrap
from tests.catalogs import build_casts_catalog, table_alignment
from tests.functions.variadic import VARIADIC_FUNCTIONS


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


@pytest.mark.parametrize(
    ("source", "expected_line"),
    [
        ("describe()", "%0 = function describe () : text"),
        ("describe(a: 1)", "%1 = function describe (a: %0) : text"),
        ("describe(b: 1, a: 2)", "%2 = function describe (b: %0, a: %1) : text"),
        ("describe_after(5, z: 1)", "%2 = function describe_after (%0, z: %1) : text"),
        ("describe_after(5)", "%1 = function describe_after (%0) : text"),
        ("1 + 2", "%2 = function + (%0, %1) : int"),
    ],
)
def test_an_argument_passed_by_name_is_written_with_its_name(
    parser: Parser, source: str, expected_line: str
) -> None:
    """An argument passed by position is a bare `%N`, as for an operator."""
    catalog = build_casts_catalog()
    plan = Builder(catalog, functions=VARIADIC_FUNCTIONS).build(parser.parse(source))
    assert expected_line in format_lqp(plan).splitlines()


def test_a_call_without_arguments_is_lifted_to_the_context_in_the_plan_text(
    parser: Parser,
) -> None:
    catalog = build_casts_catalog()
    plan = Builder(catalog, functions=VARIADIC_FUNCTIONS).build(parser.parse("rows.(describe())"))
    lines = format_lqp(plan).splitlines()
    assert lines[0] == "%0 = function describe () : text"
    assert lines[2] == "%2 = lift %0 to %1 zip_depth 0 : text @ (A,)"
