"""A cast converts each element of its operand, at every level of its lists,
through the conversion it holds."""

import pytest

from nql.catalog import SchemaCatalog
from nql.errors import ExecutionError
from nql.exec.executor import Executor
from nql.planner import lqp
from nql.planner.lqp.builder import Builder
from nql.planner.parser import Parser
from nql.types.cardinality import Axis
from nql.types.catalog import Conversion
from nql.types.default_catalog import FLOAT, INT, TEXT, TYPE_CATALOG, DefaultTypeCatalog
from nql.types.type import NqlType, wrap
from nql.values import ErrorValue, Value
from tests.catalogs import build_casts_catalog, table_alignment


class _RawExecutor(Executor):
    """Gives a node's value with its error values, without raising."""

    def raw_value(self, node: lqp.LQPNode) -> Value:
        return self._value(node)


_A = Axis(table_alignment(), optional=False)
_B = Axis(table_alignment(), optional=False)


def _cast_ints(axes: tuple[Axis, ...], value: Value, *, optional: bool = False) -> Value:
    """`value`, of type `int` at `axes`, cast to float by the default type
    catalog."""
    catalog = SchemaCatalog()
    catalog.register("xs", wrap(axes, NqlType(INT, optional=optional)), value)
    operand = lqp.ScanNode(output_type=catalog.get_type("xs"), key="xs")
    conversion = TYPE_CATALOG.conversion(INT, FLOAT)
    assert conversion is not None
    cast = lqp.CastNode(
        output_type=wrap(axes, NqlType(FLOAT, optional=optional)),
        operand=operand,
        conversion=conversion,
        cast_if=False,
    )
    return _RawExecutor(catalog).raw_value(cast)


def test_a_cast_converts_every_element_of_nested_lists_of_any_size() -> None:
    assert _cast_ints((_A, _B), [[1, 2], [], [3]]) == [[1.0, 2.0], [], [3.0]]


def test_a_null_element_stays_null() -> None:
    assert _cast_ints((_A,), [1, None], optional=True) == [1.0, None]


def test_a_null_list_stays_null() -> None:
    optional_list = Axis(table_alignment(), optional=True)
    assert _cast_ints((optional_list,), None) is None
    assert _cast_ints((optional_list, _B), [[1], None]) == [[1.0], None]


def test_an_error_value_passes_through() -> None:
    error = ErrorValue("division by zero")
    assert _cast_ints((_A,), [1, error]) == [1.0, error]
    assert _cast_ints((_A, _B), [[1], error]) == [[1.0], error]


def test_an_int_beyond_a_float_s_range_gives_an_error_value() -> None:
    assert _cast_ints((_A,), [10**400, 1]) == [
        ErrorValue("operand or result too large for a float"),
        1.0,
    ]


@pytest.mark.parametrize(
    ("source", "raises"),
    [
        (f"rows.({10**400} < weight)", True),
        (f"rows[false].({10**400} < weight)", False),
        (f"rows.((bonus * 1.0) ?? {10**400})", True),
        (f"rows[has_value(bonus)].((bonus * 1.0) ?? {10**400})", False),
    ],
)
def test_a_failing_cast_raises_only_where_the_result_needs_it(
    source: str, raises: bool, parser: Parser
) -> None:
    catalog = build_casts_catalog()
    plan = Builder(catalog).build(parser.parse(source))
    executor = Executor(catalog)
    if raises:
        with pytest.raises(ExecutionError, match="too large for a float"):
            executor.execute(plan)
    else:
        executor.execute(plan)


def _halve(value: Value) -> Value:
    assert type(value) is int
    return value / 2


def test_a_cast_runs_the_conversion_the_builders_type_catalog_declares(parser: Parser) -> None:
    """A plan built with another type catalog holds that catalog's
    conversions, and the executor runs them."""
    type_catalog = DefaultTypeCatalog(
        primitives=(INT, FLOAT, TEXT),
        conversions=(Conversion(INT, FLOAT, implicit=True, apply=_halve),),
    )
    catalog = build_casts_catalog()
    plan = Builder(catalog, type_catalog=type_catalog).build(parser.parse("rows.(mark + 0.5)"))
    assert Executor(catalog).execute(plan) == [4.0, 4.5]
