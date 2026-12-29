"""A cast gives its operand with the value `depth` levels in cast to the
output's type there. With a conversion it converts each element, at every
level of the operand's lists, and a null stays; a null at
`depth` or in the value there, where the output has no `?`, fails the value
at `depth`, with or without a conversion, and nulls above `depth` or where
the output has a `?` stay. An error value at or above `depth` stays. Within
the value at `depth`, a held error value becomes the whole value where the
cast reads it: at or above the deepest level that it converts or whose `?`
it drops. Elsewhere it is kept. The value at `depth` converts as a whole: an
element that does not convert fails it, or makes it null under `cast_if`."""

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
from nql.types.type import NqlType, optional_at, present_at, wrap
from nql.values import ErrorValue, Value
from tests.catalogs import build_casts_catalog, table_alignment
from tests.exec.test_executor.raw_executor import RawExecutor
from tests.type_checked_executor import conforms

_A = Axis(table_alignment(), optional=False)
_B = Axis(table_alignment(), optional=False)
_OPTIONAL_A = Axis(_A.alignment, optional=True)
_OPTIONAL_B = Axis(_B.alignment, optional=True)
_C = Axis(table_alignment(), optional=False)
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
    cast = cast_of(operand)
    result = RawExecutor(catalog).raw_value(cast)
    assert conforms(result, cast.output_type) is None
    return result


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
        (f"rows->({10**400} < weight)", True),
        (f"rows[false]->({10**400} < weight)", False),
        (f"rows->((bonus * 1.0) ?? {10**400})", True),
        (f"rows[has_value(bonus)]->((bonus * 1.0) ?? {10**400})", False),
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
    plan = Builder(catalog, type_catalog=type_catalog).build(parser.parse("rows->(mark + 0.5)"))
    assert Executor(catalog).execute(plan) == [4.0, 4.5]


def test_a_conversion_that_drops_the_optional_makes_a_null_element_an_error_value() -> None:
    assert _cast(
        INT, (_A,), [1, None, 3], depth=1, drops=True, optional=True, conversion=_int_to_float()
    ) == [1.0, _null("float"), 3.0]


def test_a_conversion_at_depth_0_converts_the_elements_of_each_list() -> None:
    value: Value = [[1], None, []]
    converted = _cast(
        INT, (_A, _OPTIONAL_B), value, depth=0, drops=False, conversion=_int_to_float()
    )
    assert converted == [[1.0], None, []]


def test_a_conversion_at_depth_0_gives_the_error_value_the_list_holds() -> None:
    error = ErrorValue("division by zero")
    with_error: Value = [[1], None, [], error]
    converted = _cast(
        INT, (_A, _OPTIONAL_B), with_error, depth=0, drops=False, conversion=_int_to_float()
    )
    assert converted == error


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
        _null("struct(f: int)"),
    ]
    assert _cast(_STRUCT, (), None, depth=0, optional=True, drops=True) == _null("struct(f: int)")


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
        "list(struct(f: int))"
    )
    assert _cast(_STRUCT, (_OPTIONAL_A,), [{"f": 1}], depth=0, drops=True) == [{"f": 1}]


# --- A cast converts the value at its depth as a whole ----------------------------


def _whole_float_to_int(value: Value) -> Value:
    """A conversion that fails on a float that is not whole."""
    assert type(value) is float
    if value != int(value):
        raise ExecutionError(f"cannot cast {value} to int")
    return int(value)


_FLOAT_TO_INT = Conversion(FLOAT, INT, implicit=False, apply=_whole_float_to_int)
_FAILS = ErrorValue("cannot cast 0.5 to int")


def _cast_floats(
    axes: tuple[Axis, ...],
    value: Value,
    *,
    depth: int,
    cast_if: bool,
    optional: bool = False,
    drops: bool = False,
) -> Value:
    """`value`, of type `float` at `axes`, cast to int by a conversion that
    fails on a float that is not whole; the value at `depth` converts as one,
    is optional in the output under `cast_if`, and drops the `?` at `depth`
    if `drops`."""
    operand_type = wrap(NqlType(FLOAT, optional=optional), axes)
    output_type = wrap(NqlType(INT, optional=optional), axes)
    if cast_if:
        output_type = optional_at(output_type, depth)
    if drops:
        output_type = present_at(output_type, depth)
    return _run(
        operand_type,
        value,
        lambda operand: lqp.CastNode(
            output_type=output_type,
            operand=operand,
            conversion=_FLOAT_TO_INT,
            cast_if=cast_if,
            depth=depth,
        ),
    )


def test_a_failure_replaces_the_value_at_the_depth() -> None:
    value: Value = [[1.0, 2.0], [0.5, 3.0], []]
    # At the element's level, each element converts alone.
    assert _cast_floats((_A, _B), value, depth=2, cast_if=False) == [[1, 2], [_FAILS, 3], []]
    # At depth 1, each inner list is one value: the failing one fails whole.
    assert _cast_floats((_A, _B), value, depth=1, cast_if=False) == [[1, 2], _FAILS, []]
    # At depth 0, the whole value is one.
    assert _cast_floats((_A, _B), value, depth=0, cast_if=False) == _FAILS
    assert _cast_floats((_A, _B), [[1.0], []], depth=0, cast_if=False) == [[1], []]


def test_cast_if_keeps_an_error_value_at_depth_and_above() -> None:
    error = ErrorValue("division by zero")
    # At depth 1, an error value is its own element; the failing list is null.
    assert _cast_floats((_A, _B), [[1.0], error, [0.5]], depth=1, cast_if=True) == [
        [1],
        error,
        None,
    ]
    # An error value above the depth stays.
    assert _cast_floats((_A, _B), error, depth=2, cast_if=True) == error


def test_cast_if_at_depth_0_of_a_scalar() -> None:
    assert _cast_floats((), 1.0, depth=0, cast_if=True) == 1
    assert _cast_floats((), 0.5, depth=0, cast_if=True) is None


def test_cast_if_with_three_axes_nulls_only_the_failing_value() -> None:
    value: Value = [[[1.0], []], [[2.0], [0.5]], []]
    assert _cast_floats((_A, _B, _A), value, depth=1, cast_if=True) == [[[1], []], None, []]


def test_a_failure_gives_null_under_cast_if() -> None:
    value: Value = [[1.0, 2.0], [0.5, 3.0], []]
    assert _cast_floats((_A, _B), value, depth=1, cast_if=True) == [[1, 2], None, []]
    assert _cast_floats((_A, _B), value, depth=0, cast_if=True) is None
    assert _cast_floats((_A,), [1.0, 0.5], depth=1, cast_if=True) == [1, None]


def test_a_conversion_that_drops_a_lists_question_mark_fails_the_failing_list() -> None:
    # A null list is an error value where the output has no `?`.
    assert _cast_floats(
        (_A, _OPTIONAL_B), [[0.5], None, [1.0]], depth=1, cast_if=False, drops=True
    ) == [_FAILS, _null("list(int)"), [1]]


def test_cast_if_at_the_element_keeps_a_null_element_beside_a_failure() -> None:
    assert _cast_floats((_A,), [None, 0.5, 1.0], depth=1, cast_if=True, optional=True) == [
        None,
        None,
        1,
    ]


def test_an_empty_list_converts_at_every_depth() -> None:
    for depth in range(3):
        for cast_if in (False, True):
            assert _cast_floats((_A, _B), [], depth=depth, cast_if=cast_if) == []
    assert _cast_floats((_A, _B), [[], []], depth=0, cast_if=True) == [[], []]


def test_a_null_list_stays_null_beside_a_failure() -> None:
    value: Value = [None, [0.5]]
    axes = (_A, _OPTIONAL_B)
    assert _cast_floats(axes, value, depth=1, cast_if=True) == [None, None]
    assert _cast_floats(axes, [None, [2.0]], depth=1, cast_if=False) == [None, [2]]
    assert _cast_floats(axes, value, depth=0, cast_if=True) is None
    assert _cast_floats(axes, value, depth=0, cast_if=False) == _FAILS


def test_a_null_element_stays_null_beside_a_failure() -> None:
    assert _cast_floats((_A,), [1.0, None], depth=0, cast_if=False, optional=True) == [1, None]
    assert _cast_floats((_A,), [None, 0.5], depth=0, cast_if=False, optional=True) == _FAILS
    assert _cast_floats((_A,), [None, 0.5], depth=0, cast_if=True, optional=True) is None


def test_an_error_value_in_the_value_is_the_result_with_and_without_cast_if() -> None:
    error = ErrorValue("division by zero")
    for cast_if in (False, True):
        # An error value inside the value is the result.
        assert _cast_floats((_A,), [1.0, error], depth=0, cast_if=cast_if) == error
        assert _cast_floats((_A, _B), [[1.0], error], depth=0, cast_if=cast_if) == error
        # At the element's level, the error value is its own element.
        assert _cast_floats((_A,), [1.0, error], depth=1, cast_if=cast_if) == [1, error]
        # At depth 1, only the inner list that holds it is the error.
        assert _cast_floats((_A, _B), [[1.0], [0.5, error]], depth=1, cast_if=cast_if) == [
            [1],
            error,
        ]


def test_a_cast_without_a_conversion_keeps_a_value_that_holds_an_error() -> None:
    error = ErrorValue("division by zero")
    assert _cast(FLOAT, (_OPTIONAL_A,), [1.0, error], depth=0, drops=True) == [1.0, error]
    assert _cast(FLOAT, (_A,), [1.0, error], depth=1, drops=True, optional=True) == [1.0, error]
    assert _cast(_STRUCT, (), {"f": error}, depth=0, drops=True, optional=True) == {"f": error}


def _cast_to(
    operand_type: NqlType,
    output_type: NqlType,
    value: Value,
    *,
    depth: int,
    cast_if: bool,
    conversion: Conversion | None = None,
) -> Value:
    """`value` cast at `depth` to `output_type`, whose `?`s at and below
    `depth` need not be the operand's."""
    return _run(
        operand_type,
        value,
        lambda operand: lqp.CastNode(
            output_type=output_type,
            operand=operand,
            conversion=conversion,
            cast_if=cast_if,
            depth=depth,
        ),
    )


def test_a_null_below_the_depth_where_the_output_has_no_optional_fails_the_whole_value() -> None:
    conversion = _int_to_float()
    operand_type = wrap(NqlType(INT, optional=True), (_A, _B))
    output_type = wrap(NqlType(FLOAT, optional=False), (_A, _B))
    value: Value = [[1, 2], [], [3, None], [4]]

    # Depth 1: each inner list is cast as a whole; only the one with a null fails.
    assert _cast_to(
        operand_type, output_type, value, depth=1, cast_if=False, conversion=conversion
    ) == [[1.0, 2.0], [], _null("float"), [4.0]]

    # Under `cast_if` the failing list is null.
    optional_lists = wrap(NqlType(FLOAT, optional=False), (_A, Axis(_B.alignment, optional=True)))
    assert _cast_to(
        operand_type, optional_lists, value, depth=1, cast_if=True, conversion=conversion
    ) == [[1.0, 2.0], [], None, [4.0]]


def test_a_cast_without_a_conversion_fails_a_null_where_the_output_has_no_optional() -> None:
    operand_type = wrap(NqlType(INT, optional=True), (_A,))
    output_type = wrap(NqlType(INT, optional=False), (_A,))
    assert _cast_to(operand_type, output_type, [1, None], depth=0, cast_if=False) == _null("int")
    assert _cast_to(operand_type, output_type, [1, 2], depth=0, cast_if=False) == [1, 2]


def test_a_null_where_the_output_has_no_optional_names_that_level() -> None:
    operand_type = wrap(NqlType(INT, optional=True), (_OPTIONAL_A,))
    output_type = wrap(NqlType(FLOAT, optional=False), (_A,))
    conversion = _int_to_float()

    # The null list at depth 0 is named by its list type, a null element by the element's.
    assert _cast_to(
        operand_type, output_type, None, depth=0, cast_if=False, conversion=conversion
    ) == _null("list(float)")
    assert _cast_to(
        operand_type, output_type, [1, None], depth=0, cast_if=False, conversion=conversion
    ) == _null("float")


def test_a_cast_adds_an_optional_below_its_depth_and_keeps_the_values() -> None:
    operand_type = wrap(NqlType(INT, optional=False), (_A,))
    output_type = wrap(NqlType(FLOAT, optional=True), (_A,))
    value: Value = [1, 2]
    converted = _cast_to(
        operand_type, output_type, value, depth=0, cast_if=False, conversion=_int_to_float()
    )
    assert converted == [1.0, 2.0]


def test_a_cast_if_gives_null_for_a_null_the_output_does_not_allow_and_keeps_an_allowed_null() -> (
    None
):
    operand_type = wrap(NqlType(INT, optional=True), (_OPTIONAL_A,))
    conversion = _int_to_float()
    without = wrap(NqlType(FLOAT, optional=False), (Axis(_A.alignment, optional=True),))
    with_optional = wrap(NqlType(FLOAT, optional=True), (Axis(_A.alignment, optional=True),))

    # An element that may not be null, so the list is null.
    assert (
        _cast_to(operand_type, without, [1, None], depth=0, cast_if=True, conversion=conversion)
        is None
    )
    # Elements that may be null, so the list converts.
    assert _cast_to(
        operand_type, with_optional, [1, None], depth=0, cast_if=True, conversion=conversion
    ) == [1.0, None]
    # A null list the output allows stays null.
    assert (
        _cast_to(operand_type, without, None, depth=0, cast_if=True, conversion=conversion) is None
    )


def test_a_null_beside_a_failing_conversion_gives_the_failure_or_null() -> None:
    operand_type = wrap(NqlType(FLOAT, optional=True), (_A,))
    output_type = wrap(NqlType(INT, optional=True), (_A,))
    value: Value = [None, 0.5]
    assert (
        _cast_to(operand_type, output_type, value, depth=0, cast_if=False, conversion=_FLOAT_TO_INT)
        == _FAILS
    )
    optional_list = wrap(NqlType(INT, optional=True), (_OPTIONAL_A,))
    assert (
        _cast_to(
            operand_type, optional_list, value, depth=0, cast_if=True, conversion=_FLOAT_TO_INT
        )
        is None
    )


def test_a_cast_if_without_a_conversion_gives_null_for_a_null_the_output_does_not_allow() -> None:
    operand_type = wrap(NqlType(INT, optional=True), (_A,))
    output_type = wrap(NqlType(INT, optional=False), (_OPTIONAL_A,))
    assert _cast_to(operand_type, output_type, [1, None], depth=0, cast_if=True) is None
    assert _cast_to(operand_type, output_type, [1, 2], depth=0, cast_if=True) == [1, 2]


def test_a_null_list_at_a_middle_level_below_the_depth_follows_the_output() -> None:
    operand_type = wrap(NqlType(INT, optional=False), (_A, _OPTIONAL_B, _C))
    value: Value = [[[1]], None, [[2], []]]

    # Where the output has a `?` at that level, the null stays.
    assert _cast_to(operand_type, operand_type, value, depth=0, cast_if=False) == value

    # Where it has none, the whole value fails, naming that level.
    present = wrap(NqlType(INT, optional=False), (_A, _B, _C))
    assert _cast_to(operand_type, present, value, depth=0, cast_if=False) == _null(
        "list(list(int))"
    )


# --- A cast fails on an error value only where it reads it ------------------------


_HELD = ErrorValue("division by zero")


def _ints_optional_except(dropped: tuple[int, ...]) -> NqlType:
    """A list of lists of ints, optional at every level but those in `dropped`:
    0 is the outer list, 1 an inner list and 2 an int."""
    axes = (
        Axis(_A.alignment, optional=0 not in dropped),
        Axis(_B.alignment, optional=1 not in dropped),
    )
    return wrap(NqlType(INT, optional=2 not in dropped), axes)


def _cast_dropping(dropped: tuple[int, ...], value: Value, *, cast_if: bool) -> Value:
    """`value` cast at depth 0, without a conversion, dropping the `?`s at the
    levels in `dropped`; under `cast_if` the outer list stays optional."""
    output_type = _ints_optional_except(dropped)
    if cast_if:
        output_type = optional_at(output_type, 0)
    return _cast_to(_ints_optional_except(()), output_type, value, depth=0, cast_if=cast_if)


@pytest.mark.parametrize("cast_if", [False, True])
@pytest.mark.parametrize(
    ("dropped", "reads_inner_lists", "reads_elements"),
    [
        ((), False, False),
        ((0,), False, False),
        ((1,), True, False),
        ((2,), True, True),
        ((0, 2), True, True),
    ],
)
def test_a_held_error_value_is_the_result_only_down_to_the_deepest_level_read(
    dropped: tuple[int, ...], reads_inner_lists: bool, reads_elements: bool, cast_if: bool
) -> None:
    # The value itself is an error value.
    assert _cast_dropping(dropped, _HELD, cast_if=cast_if) == _HELD

    # An inner list is an error value.
    held_list: Value = [[1], _HELD, []]
    expected_list = _HELD if reads_inner_lists else held_list
    assert _cast_dropping(dropped, held_list, cast_if=cast_if) == expected_list

    # An element is an error value.
    held_element: Value = [[], [1, _HELD]]
    expected_element = _HELD if reads_elements else held_element
    assert _cast_dropping(dropped, held_element, cast_if=cast_if) == expected_element

    # Empty lists hold nothing to read.
    assert _cast_dropping(dropped, [], cast_if=cast_if) == []
    assert _cast_dropping(dropped, [[], []], cast_if=cast_if) == [[], []]


@pytest.mark.parametrize("cast_if", [False, True])
def test_a_held_error_value_that_is_read_is_the_result_beside_a_null(cast_if: bool) -> None:
    assert _cast_dropping((2,), [[None, _HELD]], cast_if=cast_if) == _HELD
    assert _cast_dropping((2,), [[None], [_HELD]], cast_if=cast_if) == _HELD
    assert _cast_dropping((1,), [None, _HELD], cast_if=cast_if) == _HELD


def test_a_held_error_value_that_is_not_read_does_not_hide_a_null() -> None:
    value: Value = [[_HELD], None]
    assert _cast_dropping((1,), value, cast_if=False) == _null("list(int?)")
    assert _cast_dropping((1,), value, cast_if=True) is None


def test_the_levels_read_count_from_the_value_at_the_depth() -> None:
    operand_type = _ints_optional_except(())
    value: Value = [[1, _HELD], [None], []]

    # Each inner list is one value, and its elements are read.
    assert _cast_to(operand_type, _ints_optional_except((2,)), value, depth=1, cast_if=False) == [
        _HELD,
        _null("int"),
        [],
    ]

    # Only the inner list's `?` is dropped, so its elements are not read.
    assert _cast_to(operand_type, _ints_optional_except((1,)), value, depth=1, cast_if=False) == [
        [1, _HELD],
        [None],
        [],
    ]


@pytest.mark.parametrize("cast_if", [False, True])
def test_a_conversion_reads_a_held_error_value_beside_a_failing_element(cast_if: bool) -> None:
    assert _cast_floats((_A,), [0.5, _HELD], depth=0, cast_if=cast_if) == _HELD
    assert _cast_floats((_A,), [_HELD, 0.5], depth=0, cast_if=cast_if) == _HELD
    assert _cast_floats((_A, _B), [[0.5], [], [_HELD]], depth=0, cast_if=cast_if) == _HELD
    assert _cast_floats((_A, _B), [[0.5], _HELD], depth=0, cast_if=cast_if) == _HELD


def test_an_error_value_in_a_struct_element_s_field_is_never_read() -> None:
    held: Value = {"f": _HELD}
    assert _cast(_STRUCT, (_A,), [held], depth=0, optional=True, drops=True) == [held]
    assert _cast(_STRUCT, (_A,), [held, None], depth=1, optional=True, drops=True) == [
        held,
        _null("struct(f: int)"),
    ]
    operand_type = wrap(NqlType(_STRUCT, optional=True), (_A,))
    output_type = wrap(NqlType(_STRUCT, optional=False), (_A,))
    assert _cast_to(operand_type, output_type, [held], depth=0, cast_if=False) == [held]
    assert _cast_to(operand_type, output_type, [held, None], depth=0, cast_if=False) == _null(
        "struct(f: int)"
    )
    assert _cast_to(operand_type, output_type, [None, _HELD], depth=0, cast_if=False) == _HELD
