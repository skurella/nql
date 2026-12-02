import pytest

from nql.functions.builtins import BINARY_OPS, UNARY_OPS
from nql.types import BoolType, ElementType, FloatType, IntType, StructType, TextType, TimestampType
from nql.values import ErrorValue

NON_NUMERIC_ELEMENTS: list[ElementType] = [
    TextType(),
    BoolType(),
    TimestampType(),
    StructType(fields=()),
]


# --- resolve: binary ----------------------------------------------------------


@pytest.mark.parametrize("op_name", ["+", "-", "*", "%"])
def test_arithmetic_resolves_numeric_element_types(op_name: str) -> None:
    op = BINARY_OPS[op_name]
    assert op.resolve(IntType(), IntType()) == IntType()
    assert op.resolve(IntType(), FloatType()) == FloatType()
    assert op.resolve(FloatType(), FloatType()) == FloatType()


def test_division_always_resolves_to_float() -> None:
    op = BINARY_OPS["/"]
    assert op.resolve(IntType(), IntType()) == FloatType()
    assert op.resolve(IntType(), FloatType()) == FloatType()
    assert op.resolve(FloatType(), IntType()) == FloatType()
    assert op.resolve(FloatType(), FloatType()) == FloatType()


def test_floor_division_resolves_only_ints() -> None:
    op = BINARY_OPS["//"]
    assert op.resolve(IntType(), IntType()) == IntType()
    assert op.resolve(IntType(), FloatType()) is None
    assert op.resolve(FloatType(), IntType()) is None
    assert op.resolve(FloatType(), FloatType()) is None


@pytest.mark.parametrize("op_name", ["+", "-", "*", "/", "//", "%", "<", "<=", ">", ">="])
@pytest.mark.parametrize("element", NON_NUMERIC_ELEMENTS)
def test_arithmetic_and_ordering_reject_non_numeric(op_name: str, element: ElementType) -> None:
    assert BINARY_OPS[op_name].resolve(element, IntType()) is None
    assert BINARY_OPS[op_name].resolve(IntType(), element) is None


@pytest.mark.parametrize("op_name", ["<", "<=", ">", ">="])
def test_ordering_resolves_to_bool(op_name: str) -> None:
    assert BINARY_OPS[op_name].resolve(IntType(), FloatType()) == BoolType()


@pytest.mark.parametrize("op_name", ["=", "!="])
def test_equality_resolves_same_scalar_kind_or_two_numbers(op_name: str) -> None:
    op = BINARY_OPS[op_name]
    assert op.resolve(TextType(), TextType()) == BoolType()
    assert op.resolve(BoolType(), BoolType()) == BoolType()
    assert op.resolve(IntType(), FloatType()) == BoolType()
    assert op.resolve(TextType(), IntType()) is None
    assert op.resolve(TimestampType(), TimestampType()) is None
    assert op.resolve(StructType(fields=()), StructType(fields=())) is None


@pytest.mark.parametrize("op_name", ["and", "or"])
def test_and_or_resolve_only_bools(op_name: str) -> None:
    op = BINARY_OPS[op_name]
    assert op.resolve(BoolType(), BoolType()) == BoolType()
    assert op.resolve(BoolType(), IntType()) is None


# --- resolve: unary -----------------------------------------------------------


def test_negation_preserves_numeric_scalar_kind() -> None:
    op = UNARY_OPS["-"]
    assert op.resolve(IntType()) == IntType()
    assert op.resolve(FloatType()) == FloatType()


@pytest.mark.parametrize("element", NON_NUMERIC_ELEMENTS)
def test_negation_rejects_non_numeric(element: ElementType) -> None:
    assert UNARY_OPS["-"].resolve(element) is None


def test_not_resolves_only_bool() -> None:
    op = UNARY_OPS["not"]
    assert op.resolve(BoolType()) == BoolType()
    assert op.resolve(IntType()) is None


# --- apply: error values ------------------------------------------------------


def test_failing_operator_gives_error_value() -> None:
    assert BINARY_OPS["//"].apply([1, 2], [1, 0]) == [1, ErrorValue("division by zero")]


def test_error_value_operand_wins_over_null() -> None:
    error = ErrorValue("division by zero")
    assert BINARY_OPS["+"].apply(None, error) == error
    assert BINARY_OPS["+"].apply(error, None) == error
    assert UNARY_OPS["-"].apply(error) == error


@pytest.mark.parametrize(("op_name", "deciding"), [("and", False), ("or", True)])
def test_deciding_side_drops_error_on_either_side(op_name: str, deciding: bool) -> None:
    error = ErrorValue("division by zero")
    op = BINARY_OPS[op_name]
    assert op.apply(deciding, error) is deciding
    assert op.apply(error, deciding) is deciding
    assert op.apply(not deciding, error) == error
    assert op.apply(error, not deciding) == error
    assert op.apply(None, error) == error
