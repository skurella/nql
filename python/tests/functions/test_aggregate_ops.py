import pytest

from nql.errors import ExecutionError
from nql.functions.builtins import LIST_FUNCTIONS
from nql.functions.declarations import AggregateFunction
from nql.types import BoolType, ElementType, FloatType, IntType, StructType, TextType, TimestampType
from nql.values import ErrorValue

NON_NUMERIC_ELEMENTS: list[ElementType] = [
    TextType(),
    BoolType(),
    TimestampType(),
    StructType(fields=()),
]


def _aggregate(name: str) -> AggregateFunction:
    """The built-in aggregate called `name`."""
    function = LIST_FUNCTIONS[name]
    assert isinstance(function, AggregateFunction)
    return function


# --- resolve: count -----------------------------------------------------------


def test_count_resolve_returns_int_for_any_element_type() -> None:
    op = _aggregate("count")
    assert op.resolve(IntType()) == IntType()
    assert op.resolve(FloatType()) == IntType()
    assert op.resolve(TextType()) == IntType()
    assert op.resolve(BoolType()) == IntType()
    assert op.resolve(TimestampType()) == IntType()
    assert op.resolve(StructType(fields=())) == IntType()


# --- resolve: sum / min / max -------------------------------------------------


@pytest.mark.parametrize("op_name", ["sum", "min", "max"])
def test_sum_min_max_preserve_numeric_scalar_kind(op_name: str) -> None:
    op = _aggregate(op_name)
    assert op.resolve(IntType()) == IntType()
    assert op.resolve(FloatType()) == FloatType()


@pytest.mark.parametrize("op_name", ["sum", "min", "max"])
@pytest.mark.parametrize("element", NON_NUMERIC_ELEMENTS)
def test_sum_min_max_reject_non_numeric(op_name: str, element: ElementType) -> None:
    assert _aggregate(op_name).resolve(element) is None


# --- resolve: avg -------------------------------------------------------------


def test_avg_returns_float_for_int_input() -> None:
    assert _aggregate("avg").resolve(IntType()) == FloatType()


def test_avg_returns_float_for_float_input() -> None:
    assert _aggregate("avg").resolve(FloatType()) == FloatType()


@pytest.mark.parametrize("element", NON_NUMERIC_ELEMENTS)
def test_avg_rejects_non_numeric(element: ElementType) -> None:
    assert _aggregate("avg").resolve(element) is None


# --- resolve: any / all -------------------------------------------------------


@pytest.mark.parametrize("op_name", ["any", "all"])
def test_any_all_resolve_bool(op_name: str) -> None:
    assert _aggregate(op_name).resolve(BoolType()) == BoolType()


@pytest.mark.parametrize("op_name", ["any", "all"])
@pytest.mark.parametrize(
    "element", [IntType(), FloatType(), TextType(), TimestampType(), StructType(fields=())]
)
def test_any_all_reject_non_bool(op_name: str, element: ElementType) -> None:
    assert _aggregate(op_name).resolve(element) is None


# --- apply: count -------------------------------------------------------------


def test_count_apply_zero_for_empty() -> None:
    assert _aggregate("count").apply([]) == 0


def test_count_apply_counts_struct_rows() -> None:
    assert _aggregate("count").apply([{"a": 1}, {"a": 2}, {"a": 3}]) == 3


def test_count_apply_counts_scalar_rows() -> None:
    assert _aggregate("count").apply([10, 20, 30]) == 3


# --- apply: sum ---------------------------------------------------------------


def test_sum_apply_zero_for_empty() -> None:
    assert _aggregate("sum").apply([]) == 0


def test_sum_apply_int_column() -> None:
    assert _aggregate("sum").apply([1, 2, 3]) == 6


def test_sum_apply_float_column() -> None:
    assert _aggregate("sum").apply([1.5, 2.5, 1.0]) == 5.0


def test_sum_apply_rejects_bool_at_runtime() -> None:
    with pytest.raises(AssertionError):
        _aggregate("sum").apply([True, False, True])


# --- apply: min / max ---------------------------------------------------------


def test_min_apply_int() -> None:
    assert _aggregate("min").apply([5, 2, 8, 1, 4]) == 1


def test_max_apply_int() -> None:
    assert _aggregate("max").apply([5, 2, 8, 1, 4]) == 8


def test_min_apply_float() -> None:
    assert _aggregate("min").apply([3.14, 2.71, 1.41]) == 1.41


def test_max_apply_float() -> None:
    assert _aggregate("max").apply([3.14, 2.71, 1.41]) == 3.14


@pytest.mark.parametrize("op_name", ["min", "max"])
def test_min_max_apply_raises_on_empty(op_name: str) -> None:
    with pytest.raises(ExecutionError, match="empty"):
        _aggregate(op_name).apply([])


@pytest.mark.parametrize("op_name", ["min", "max"])
def test_min_max_apply_rejects_bool_at_runtime(op_name: str) -> None:
    with pytest.raises(AssertionError):
        _aggregate(op_name).apply([True, False])


# --- apply: avg ---------------------------------------------------------------


def test_avg_apply_int_column_returns_float() -> None:
    result = _aggregate("avg").apply([1, 2, 3])
    assert result == 2.0
    assert isinstance(result, float)


def test_avg_apply_float_column() -> None:
    assert _aggregate("avg").apply([1.0, 2.0, 4.0]) == 7.0 / 3.0


def test_avg_apply_int_column_does_not_truncate() -> None:
    # `(1 + 2) / 2 = 1.5`, not `1`.
    assert _aggregate("avg").apply([1, 2]) == 1.5


def test_avg_apply_raises_on_empty() -> None:
    with pytest.raises(ExecutionError, match="empty"):
        _aggregate("avg").apply([])


def test_avg_apply_rejects_bool_at_runtime() -> None:
    with pytest.raises(AssertionError):
        _aggregate("avg").apply([True, False, True])


# --- apply: any / all ---------------------------------------------------------


@pytest.mark.parametrize(
    ("values", "expected_any", "expected_all"),
    [
        ([], False, True),
        ([True, True], True, True),
        ([False, False], False, False),
        ([False, True, False], True, False),
    ],
)
def test_any_all_apply(values: list[bool], expected_any: bool, expected_all: bool) -> None:
    assert _aggregate("any").apply(list(values)) is expected_any
    assert _aggregate("all").apply(list(values)) is expected_all


@pytest.mark.parametrize("op_name", ["any", "all"])
def test_any_all_apply_rejects_non_bool_at_runtime(op_name: str) -> None:
    with pytest.raises(AssertionError):
        _aggregate(op_name).apply([1, 0])


# --- registry shape -----------------------------------------------------------


def test_registry_has_all_ops() -> None:
    aggregates = {
        name for name, function in LIST_FUNCTIONS.items() if isinstance(function, AggregateFunction)
    }
    assert aggregates == {"count", "sum", "min", "max", "avg", "any", "all"}


def test_registry_op_names_match_keys() -> None:
    for key, op in LIST_FUNCTIONS.items():
        assert op.name == key


# --- apply: error values ------------------------------------------------------


def test_count_does_not_read_error_elements() -> None:
    assert _aggregate("count").takes_error_elements
    assert _aggregate("count").apply([1, ErrorValue("division by zero")]) == 2


@pytest.mark.parametrize(
    ("op_name", "values", "expected"),
    [
        ("any", [ErrorValue("e"), True], True),
        ("any", [False, ErrorValue("e")], ErrorValue("e")),
        ("all", [ErrorValue("e"), False], False),
        ("all", [True, ErrorValue("e")], ErrorValue("e")),
    ],
)
def test_any_all_join_error_elements_like_or_and(
    op_name: str, values: list[bool | ErrorValue], expected: bool | ErrorValue
) -> None:
    assert _aggregate(op_name).takes_error_elements
    assert _aggregate(op_name).apply(list(values)) == expected


@pytest.mark.parametrize("op_name", ["sum", "min", "max", "avg"])
def test_other_aggregates_do_not_take_error_elements(op_name: str) -> None:
    assert not _aggregate(op_name).takes_error_elements
