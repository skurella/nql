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
from tests.exec.test_executor.raw_executor import RawExecutor

_A = Axis(table_alignment(), optional=False)
_B = Axis(table_alignment(), optional=False)


def _cast_ints(axes: tuple[Axis, ...], value: Value, *, optional: bool = False) -> Value:
    """`value`, of type `int` at `axes`, cast to float by the default type
    catalog."""
    catalog = SchemaCatalog()
    catalog.register("xs", wrap(NqlType(INT, optional=optional), axes), value)
    operand = lqp.ScanNode(output_type=catalog.get_type("xs"), key="xs")
    conversion = TYPE_CATALOG.conversion(INT, FLOAT)
    assert conversion is not None
    cast = lqp.CastNode(
        output_type=wrap(NqlType(FLOAT, optional=optional), axes),
        operand=operand,
        conversion=conversion,
        cast_if=False,
        depth=len(axes),
    )
    return RawExecutor(catalog).raw_value(cast)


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


# --- A cast converts the value at its depth as one ----------------------------


def _cast_floats(
    axes: tuple[Axis, ...], value: Value, *, depth: int, cast_if: bool, optional: bool = False
) -> Value:
    """`value`, of type `float` at `axes`, cast to int by the default type
    catalog; the value at `depth` converts as one."""
    catalog = SchemaCatalog()
    catalog.register("xs", wrap(NqlType(FLOAT, optional=optional), axes), value)
    operand = lqp.ScanNode(output_type=catalog.get_type("xs"), key="xs")
    output_axes = tuple(
        Axis(axis.alignment, optional=axis.optional or (cast_if and index == depth))
        for index, axis in enumerate(axes)
    )
    output_optional = optional or (cast_if and depth == len(axes))
    cast = lqp.CastNode(
        output_type=wrap(NqlType(INT, optional=output_optional), output_axes),
        operand=operand,
        conversion=TYPE_CATALOG.conversion(FLOAT, INT),
        cast_if=cast_if,
        depth=depth,
    )
    return RawExecutor(catalog).raw_value(cast)


def test_a_failure_replaces_the_value_at_the_depth() -> None:
    value: Value = [[1.0, 2.0], [0.5, 3.0], []]
    fails = ErrorValue("cannot cast 0.5 to int")
    # At the element's level, each element converts alone.
    assert _cast_floats((_A, _B), value, depth=2, cast_if=False) == [[1, 2], [fails, 3], []]
    # At depth 1, each inner list is one value: the failing one fails whole.
    assert _cast_floats((_A, _B), value, depth=1, cast_if=False) == [[1, 2], fails, []]
    # At depth 0, the whole value is one.
    assert _cast_floats((_A, _B), value, depth=0, cast_if=False) == fails
    assert _cast_floats((_A, _B), [[1.0], []], depth=0, cast_if=False) == [[1], []]


def test_a_failure_gives_null_under_cast_if() -> None:
    value: Value = [[1.0, 2.0], [0.5, 3.0], []]
    assert _cast_floats((_A, _B), value, depth=1, cast_if=True) == [[1, 2], None, []]
    assert _cast_floats((_A, _B), value, depth=0, cast_if=True) is None
    assert _cast_floats((_A,), [1.0, 0.5], depth=1, cast_if=True) == [1, None]


def test_an_element_fails_alone_at_the_element_level() -> None:
    fails = ErrorValue("cannot cast 0.5 to int")
    assert _cast_floats((_A,), [1.0, 0.5], depth=1, cast_if=False) == [1, fails]


def test_an_empty_list_converts_at_every_depth() -> None:
    for depth in range(3):
        for cast_if in (False, True):
            assert _cast_floats((_A, _B), [], depth=depth, cast_if=cast_if) == []
    assert _cast_floats((_A, _B), [[], []], depth=0, cast_if=True) == [[], []]


def test_a_null_list_stays_null_at_every_depth() -> None:
    optional_list = Axis(table_alignment(), optional=True)
    assert _cast_floats((optional_list,), None, depth=0, cast_if=False) is None
    assert _cast_floats((optional_list,), None, depth=0, cast_if=True) is None
    assert _cast_floats((_A, optional_list), [None, [0.5]], depth=1, cast_if=True) == [None, None]
    assert _cast_floats((_A, optional_list), [None, [2.0]], depth=1, cast_if=False) == [None, [2]]
    assert _cast_floats((_A, optional_list), [None, [0.5]], depth=0, cast_if=True) is None


def test_a_null_element_stays_null_beside_a_failure() -> None:
    fails = ErrorValue("cannot cast 0.5 to int")
    assert _cast_floats((_A,), [1.0, None], depth=0, cast_if=False, optional=True) == [1, None]
    assert _cast_floats((_A,), [None, 0.5], depth=0, cast_if=False, optional=True) == fails
    assert _cast_floats((_A,), [None, 0.5], depth=0, cast_if=True, optional=True) is None


def test_an_error_value_in_the_value_makes_the_whole_value_that_error_under_cast_if_too() -> None:
    error = ErrorValue("division by zero")
    for cast_if in (False, True):
        # An error value that is the value, or inside it, is the result.
        assert _cast_floats((_A,), [1.0, error], depth=0, cast_if=cast_if) == error
        assert _cast_floats((_A, _B), [[1.0], error], depth=0, cast_if=cast_if) == error
        # Beside a failing element, the error value wins.
        assert _cast_floats((_A,), [0.5, error], depth=0, cast_if=cast_if) == error
        # At the element's level, the error value is its own element.
        assert _cast_floats((_A,), [1.0, error], depth=1, cast_if=cast_if) == [1, error]
        # At depth 1, only the inner list that holds it is the error.
        assert _cast_floats((_A, _B), [[1.0], [0.5, error]], depth=1, cast_if=cast_if) == [
            [1],
            error,
        ]
