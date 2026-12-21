"""A cast gives its operand with the value `depth` levels in cast to the
output's type there. With a conversion it converts each element, at every
level of the operand's lists, and a null or error value stays; a null at
`depth` where the output has no `?` is an error value, with or without a
conversion, and nulls at other levels stay."""

from collections.abc import Callable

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
from nql.types.element import ElementType, FieldDef, StructType
from nql.types.type import NqlType, present_at, wrap
from nql.values import ErrorValue, Value
from tests.catalogs import build_casts_catalog, table_alignment
from tests.exec.test_executor.raw_executor import RawExecutor
from tests.type_checked_executor import conforms

_A = Axis(table_alignment(), optional=False)
_B = Axis(table_alignment(), optional=False)
_OPTIONAL_A = Axis(_A.alignment, optional=True)
_OPTIONAL_B = Axis(_B.alignment, optional=True)
_STRUCT = StructType(fields=(FieldDef("f", NqlType(INT, optional=False)),))


def _int_to_float() -> Conversion:
    """The default type catalog's conversion from int to float."""
    conversion = TYPE_CATALOG.conversion(INT, FLOAT)
    assert conversion is not None
    return conversion


def _run(
    operand_type: NqlType, value: Value, cast_of: Callable[[lqp.LQPNode], lqp.CastNode]
) -> Value:
    """The value of the cast `cast_of` builds over a scan of `value`."""
    catalog = SchemaCatalog()
    assert conforms(value, operand_type) is None
    catalog.register("xs", operand_type, value)
    operand = lqp.ScanNode(output_type=catalog.get_type("xs"), key="xs")
    return RawExecutor(catalog).raw_value(cast_of(operand))


def _cast(
    kind: ElementType,
    axes: tuple[Axis, ...],
    value: Value,
    *,
    depth: int,
    drops: bool,
    optional: bool = False,
    conversion: Conversion | None = None,
) -> Value:
    """`value`, of an element of `kind` at `axes`, cast at `depth`: converted
    by `conversion` if there is one, and with the `?` at `depth` dropped if
    `drops`; otherwise the output keeps the operand's `?`s."""
    operand_type = wrap(NqlType(kind, optional=optional), axes)
    output_kind = kind if conversion is None else conversion.target
    output_type = wrap(NqlType(output_kind, optional=optional), axes)
    if drops:
        output_type = present_at(output_type, depth)
    return _run(
        operand_type,
        value,
        lambda operand: lqp.CastNode(
            output_type=output_type,
            operand=operand,
            conversion=conversion,
            cast_if=False,
            depth=depth,
        ),
    )


def _cast_ints(axes: tuple[Axis, ...], value: Value, *, optional: bool = False) -> Value:
    """`value`, of type `int` at `axes`, cast to float by the default type
    catalog."""
    return _cast(
        INT,
        axes,
        value,
        depth=len(axes),
        drops=False,
        conversion=_int_to_float(),
        optional=optional,
    )


def _null(target: str) -> ErrorValue:
    return ErrorValue(f"'{target}' is not optional, but found null")


def test_a_cast_converts_every_element_of_nested_lists_of_any_size() -> None:
    assert _cast_ints((_A, _B), [[1, 2], [], [3]]) == [[1.0, 2.0], [], [3.0]]


def test_a_null_element_stays_null() -> None:
    assert _cast_ints((_A,), [1, None], optional=True) == [1.0, None]


def test_a_null_list_stays_null() -> None:
    assert _cast_ints((_OPTIONAL_A,), None) is None
    assert _cast_ints((_A, _OPTIONAL_B), [[1], None]) == [[1.0], None]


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


def test_a_conversion_that_drops_the_optional_makes_a_null_element_an_error_value() -> None:
    assert _cast(
        INT, (_A,), [1, None, 3], depth=1, drops=True, optional=True, conversion=_int_to_float()
    ) == [1.0, _null("float"), 3.0]


def test_a_conversion_at_depth_0_converts_the_elements_of_each_list() -> None:
    error = ErrorValue("division by zero")
    value: Value = [[1], None, [], error]
    converted = _cast(
        INT, (_A, _OPTIONAL_B), value, depth=0, drops=False, conversion=_int_to_float()
    )
    assert converted == [[1.0], None, [], error]


def test_a_null_value_is_an_error_value_at_depth_0() -> None:
    assert _cast(INT, (), None, depth=0, optional=True, drops=True) == _null("int")
    assert _cast(INT, (), 5, depth=0, optional=True, drops=True) == 5


def test_each_null_element_is_an_error_value_in_lists_of_any_size() -> None:
    assert _cast(INT, (_A,), [1, None, 3], depth=1, optional=True, drops=True) == [
        1,
        _null("int"),
        3,
    ]
    assert _cast(INT, (_A,), [None], depth=1, optional=True, drops=True) == [_null("int")]
    assert _cast(INT, (_A,), [], depth=1, optional=True, drops=True) == []


def test_a_null_list_is_an_error_value_at_the_depth_of_an_optional_list() -> None:
    assert _cast(INT, (_OPTIONAL_A,), None, depth=0, drops=True) == _null("list(int)")
    assert _cast(INT, (_OPTIONAL_A,), [], depth=0, drops=True) == []
    assert _cast(INT, (_OPTIONAL_A, _B), [[1], []], depth=0, drops=True) == [[1], []]
    assert _cast(INT, (_OPTIONAL_A, _B), None, depth=0, drops=True) == _null("list(list(int))")


def test_a_null_list_inside_a_list_is_checked_at_its_depth() -> None:
    value: Value = [[1], None, []]
    assert _cast(INT, (_A, _OPTIONAL_B), value, depth=1, drops=True) == [
        [1],
        _null("list(int)"),
        [],
    ]


def test_each_null_element_is_an_error_value_in_nested_lists_of_any_size() -> None:
    value: Value = [[1, None], [], [None], [3]]
    assert _cast(INT, (_A, _B), value, depth=2, optional=True, drops=True) == [
        [1, _null("int")],
        [],
        [_null("int")],
        [3],
    ]


def test_nulls_above_the_depth_stay_null() -> None:
    value: Value = [[None, 2], None, []]
    assert _cast(INT, (_OPTIONAL_A, _OPTIONAL_B), value, depth=2, optional=True, drops=True) == [
        [_null("int"), 2],
        None,
        [],
    ]
    assert _cast(INT, (_OPTIONAL_A, _OPTIONAL_B), None, depth=2, optional=True, drops=True) is None


def test_nulls_below_the_depth_stay_null() -> None:
    value: Value = [[1, None], None]
    assert _cast(INT, (_OPTIONAL_A, _OPTIONAL_B), value, depth=0, optional=True, drops=True) == [
        [1, None],
        None,
    ]


def test_an_error_value_stays_at_and_above_the_depth() -> None:
    error = ErrorValue("division by zero")
    assert _cast(INT, (_A,), [error, None], depth=1, optional=True, drops=True) == [
        error,
        _null("int"),
    ]
    assert _cast(INT, (), error, depth=0, optional=True, drops=True) == error
    value: Value = [[1, None], error]
    assert _cast(INT, (_A, _B), value, depth=2, optional=True, drops=True) == [
        [1, _null("int")],
        error,
    ]


def test_a_struct_element_is_checked() -> None:
    assert _cast(_STRUCT, (_A,), [{"f": 1}, None], depth=1, optional=True, drops=True) == [
        {"f": 1},
        _null("struct{f: int}"),
    ]
    assert _cast(_STRUCT, (), None, depth=0, optional=True, drops=True) == _null("struct{f: int}")


def test_a_conversion_that_drops_a_list_s_optional_makes_a_null_list_an_error_value() -> None:
    conversion = _int_to_float()
    assert _cast(INT, (_OPTIONAL_A,), None, depth=0, drops=True, conversion=conversion) == _null(
        "list(float)"
    )
    assert _cast(INT, (_OPTIONAL_A,), [1], depth=0, drops=True, conversion=conversion) == [1.0]


def test_an_empty_outer_list_stays_empty_at_depth_2() -> None:
    assert _cast(INT, (_A, _B), [], depth=2, drops=True, optional=True) == []


def test_an_optional_list_of_structs_is_checked_at_depth_0() -> None:
    assert _cast(_STRUCT, (_OPTIONAL_A,), None, depth=0, drops=True) == _null(
        "list(struct{f: int})"
    )
    assert _cast(_STRUCT, (_OPTIONAL_A,), [{"f": 1}], depth=0, drops=True) == [{"f": 1}]
