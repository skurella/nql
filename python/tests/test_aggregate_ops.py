import pytest

from nql.exec.ops import AGGREGATE_OPS
from nql.types import (
    Alignment,
    BoolType,
    FloatType,
    IntType,
    NqlType,
    StructType,
    TextType,
    TimestampType,
)

ALIGNMENT = Alignment()
INNER_ALIGNMENT = Alignment()

NON_NUMERIC_OPERANDS: list[NqlType] = [
    TextType(cardinality=(ALIGNMENT,)),
    BoolType(cardinality=(ALIGNMENT,)),
    TimestampType(cardinality=(ALIGNMENT,)),
    StructType(fields=(), cardinality=(ALIGNMENT,)),
]


# --- resolve: count -----------------------------------------------------------


def test_count_resolve_returns_int_for_any_operand_element_type() -> None:
    op = AGGREGATE_OPS["count"]
    assert op.resolve(IntType(cardinality=(ALIGNMENT,)), ()) == IntType()
    assert op.resolve(FloatType(cardinality=(ALIGNMENT,)), ()) == IntType()
    assert op.resolve(TextType(cardinality=(ALIGNMENT,)), ()) == IntType()
    assert op.resolve(BoolType(cardinality=(ALIGNMENT,)), ()) == IntType()
    assert op.resolve(TimestampType(cardinality=(ALIGNMENT,)), ()) == IntType()
    assert op.resolve(StructType(fields=(), cardinality=(ALIGNMENT,)), ()) == IntType()


def test_count_resolve_collapses_all_axes_at_top_level() -> None:
    operand = IntType(cardinality=(ALIGNMENT, INNER_ALIGNMENT))
    assert AGGREGATE_OPS["count"].resolve(operand, ()) == IntType()


def test_count_resolve_collapses_to_context() -> None:
    operand = IntType(cardinality=(ALIGNMENT, INNER_ALIGNMENT))
    assert AGGREGATE_OPS["count"].resolve(operand, (ALIGNMENT,)) == IntType(
        cardinality=(ALIGNMENT,)
    )


def test_count_resolve_rejects_operand_at_context() -> None:
    operand = IntType(cardinality=(ALIGNMENT,))
    assert AGGREGATE_OPS["count"].resolve(operand, (ALIGNMENT,)) is None


def test_count_resolve_folds_axes_not_shared_with_context() -> None:
    operand = IntType(cardinality=(INNER_ALIGNMENT,))
    assert AGGREGATE_OPS["count"].resolve(operand, (ALIGNMENT,)) == IntType()


def test_count_resolve_rejects_singleton_operand() -> None:
    assert AGGREGATE_OPS["count"].resolve(IntType(), ()) is None


# --- resolve: sum / min / max -------------------------------------------------


@pytest.mark.parametrize("op_name", ["sum", "min", "max"])
def test_sum_min_max_preserve_numeric_scalar_kind(op_name: str) -> None:
    op = AGGREGATE_OPS[op_name]
    assert op.resolve(IntType(cardinality=(ALIGNMENT,)), ()) == IntType()
    assert op.resolve(FloatType(cardinality=(ALIGNMENT,)), ()) == FloatType()


@pytest.mark.parametrize("op_name", ["sum", "min", "max"])
def test_sum_min_max_collapse_to_context(op_name: str) -> None:
    op = AGGREGATE_OPS[op_name]
    operand = IntType(cardinality=(ALIGNMENT, INNER_ALIGNMENT))
    assert op.resolve(operand, ()) == IntType()
    assert op.resolve(operand, (ALIGNMENT,)) == IntType(cardinality=(ALIGNMENT,))


@pytest.mark.parametrize("op_name", ["sum", "min", "max"])
def test_sum_min_max_reject_singleton_operand(op_name: str) -> None:
    assert AGGREGATE_OPS[op_name].resolve(IntType(), ()) is None


@pytest.mark.parametrize("op_name", ["sum", "min", "max"])
@pytest.mark.parametrize("operand", NON_NUMERIC_OPERANDS)
def test_sum_min_max_reject_non_numeric(op_name: str, operand: NqlType) -> None:
    op = AGGREGATE_OPS[op_name]
    assert op.resolve(operand, ()) is None


# --- resolve: avg -------------------------------------------------------------


def test_avg_returns_float_for_int_input() -> None:
    assert AGGREGATE_OPS["avg"].resolve(IntType(cardinality=(ALIGNMENT,)), ()) == FloatType()


def test_avg_returns_float_for_float_input() -> None:
    assert AGGREGATE_OPS["avg"].resolve(FloatType(cardinality=(ALIGNMENT,)), ()) == FloatType()


def test_avg_collapses_to_context() -> None:
    operand = IntType(cardinality=(ALIGNMENT, INNER_ALIGNMENT))
    assert AGGREGATE_OPS["avg"].resolve(operand, ()) == FloatType()
    assert AGGREGATE_OPS["avg"].resolve(operand, (ALIGNMENT,)) == FloatType(
        cardinality=(ALIGNMENT,)
    )


def test_avg_rejects_singleton_operand() -> None:
    assert AGGREGATE_OPS["avg"].resolve(IntType(), ()) is None


@pytest.mark.parametrize("operand", NON_NUMERIC_OPERANDS)
def test_avg_rejects_non_numeric(operand: NqlType) -> None:
    assert AGGREGATE_OPS["avg"].resolve(operand, ()) is None


# --- apply: count -------------------------------------------------------------


def test_count_apply_zero_for_empty() -> None:
    assert AGGREGATE_OPS["count"].apply([]) == 0


def test_count_apply_counts_struct_rows() -> None:
    assert AGGREGATE_OPS["count"].apply([{"a": 1}, {"a": 2}, {"a": 3}]) == 3


def test_count_apply_counts_scalar_rows() -> None:
    assert AGGREGATE_OPS["count"].apply([10, 20, 30]) == 3


# --- apply: sum ---------------------------------------------------------------


def test_sum_apply_zero_for_empty() -> None:
    assert AGGREGATE_OPS["sum"].apply([]) == 0


def test_sum_apply_int_column() -> None:
    assert AGGREGATE_OPS["sum"].apply([1, 2, 3]) == 6


def test_sum_apply_float_column() -> None:
    assert AGGREGATE_OPS["sum"].apply([1.5, 2.5, 1.0]) == 5.0


def test_sum_apply_rejects_bool_at_runtime() -> None:
    with pytest.raises(AssertionError):
        AGGREGATE_OPS["sum"].apply([True, False, True])


# --- apply: min / max ---------------------------------------------------------


def test_min_apply_int() -> None:
    assert AGGREGATE_OPS["min"].apply([5, 2, 8, 1, 4]) == 1


def test_max_apply_int() -> None:
    assert AGGREGATE_OPS["max"].apply([5, 2, 8, 1, 4]) == 8


def test_min_apply_float() -> None:
    assert AGGREGATE_OPS["min"].apply([3.14, 2.71, 1.41]) == 1.41


def test_max_apply_float() -> None:
    assert AGGREGATE_OPS["max"].apply([3.14, 2.71, 1.41]) == 3.14


@pytest.mark.parametrize("op_name", ["min", "max"])
def test_min_max_apply_asserts_on_empty(op_name: str) -> None:
    with pytest.raises(AssertionError, match="empty"):
        AGGREGATE_OPS[op_name].apply([])


@pytest.mark.parametrize("op_name", ["min", "max"])
def test_min_max_apply_rejects_bool_at_runtime(op_name: str) -> None:
    with pytest.raises(AssertionError):
        AGGREGATE_OPS[op_name].apply([True, False])


# --- apply: avg ---------------------------------------------------------------


def test_avg_apply_int_column_returns_float() -> None:
    result = AGGREGATE_OPS["avg"].apply([1, 2, 3])
    assert result == 2.0
    assert isinstance(result, float)


def test_avg_apply_float_column() -> None:
    assert AGGREGATE_OPS["avg"].apply([1.0, 2.0, 4.0]) == 7.0 / 3.0


def test_avg_apply_int_column_does_not_truncate() -> None:
    # `(1 + 2) / 2 = 1.5`, not `1`. This is the documented departure from
    # `/`'s integer-truncating behavior on int operands.
    assert AGGREGATE_OPS["avg"].apply([1, 2]) == 1.5


def test_avg_apply_asserts_on_empty() -> None:
    with pytest.raises(AssertionError, match="empty"):
        AGGREGATE_OPS["avg"].apply([])


def test_avg_apply_rejects_bool_at_runtime() -> None:
    with pytest.raises(AssertionError):
        AGGREGATE_OPS["avg"].apply([True, False, True])


# --- registry shape -----------------------------------------------------------


def test_registry_has_all_five_ops() -> None:
    assert set(AGGREGATE_OPS.keys()) == {"count", "sum", "min", "max", "avg"}


def test_registry_op_names_match_keys() -> None:
    for key, op in AGGREGATE_OPS.items():
        assert op.name == key
