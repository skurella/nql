import pytest

from nql.functions.builtins import BINARY_OPS, UNARY_OPS
from nql.types.default_catalog import FLOAT, INT, TEXT, TIMESTAMP
from nql.types.element import BOOL, ElementType, StructType
from nql.values import ErrorValue

NON_NUMERIC_ELEMENTS: list[ElementType] = [
    TEXT,
    BOOL,
    TIMESTAMP,
    StructType(fields=()),
]


# --- resolve: binary ----------------------------------------------------------


@pytest.mark.parametrize("op_name", ["+", "-", "*", "%"])
def test_arithmetic_resolves_numeric_element_types(op_name: str) -> None:
    op = BINARY_OPS[op_name]
    assert op.resolve(INT, INT) == INT
    assert op.resolve(INT, FLOAT) == FLOAT
    assert op.resolve(FLOAT, FLOAT) == FLOAT


def test_division_always_resolves_to_float() -> None:
    op = BINARY_OPS["/"]
    assert op.resolve(INT, INT) == FLOAT
    assert op.resolve(INT, FLOAT) == FLOAT
    assert op.resolve(FLOAT, INT) == FLOAT
    assert op.resolve(FLOAT, FLOAT) == FLOAT


def test_floor_division_resolves_only_ints() -> None:
    op = BINARY_OPS["//"]
    assert op.resolve(INT, INT) == INT
    assert op.resolve(INT, FLOAT) is None
    assert op.resolve(FLOAT, INT) is None
    assert op.resolve(FLOAT, FLOAT) is None


@pytest.mark.parametrize("op_name", ["+", "-", "*", "/", "//", "%", "<", "<=", ">", ">="])
@pytest.mark.parametrize("element", NON_NUMERIC_ELEMENTS)
def test_arithmetic_and_ordering_reject_non_numeric(op_name: str, element: ElementType) -> None:
    assert BINARY_OPS[op_name].resolve(element, INT) is None
    assert BINARY_OPS[op_name].resolve(INT, element) is None


@pytest.mark.parametrize("op_name", ["<", "<=", ">", ">="])
def test_ordering_resolves_to_bool(op_name: str) -> None:
    assert BINARY_OPS[op_name].resolve(INT, FLOAT) == BOOL


@pytest.mark.parametrize("op_name", ["=", "!="])
def test_equality_resolves_same_scalar_kind_or_two_numbers(op_name: str) -> None:
    op = BINARY_OPS[op_name]
    assert op.resolve(TEXT, TEXT) == BOOL
    assert op.resolve(BOOL, BOOL) == BOOL
    assert op.resolve(INT, FLOAT) == BOOL
    assert op.resolve(TEXT, INT) is None
    assert op.resolve(TIMESTAMP, TIMESTAMP) is None
    assert op.resolve(StructType(fields=()), StructType(fields=())) is None


@pytest.mark.parametrize("op_name", ["and", "or"])
def test_and_or_resolve_only_bools(op_name: str) -> None:
    op = BINARY_OPS[op_name]
    assert op.resolve(BOOL, BOOL) == BOOL
    assert op.resolve(BOOL, INT) is None


# --- resolve: unary -----------------------------------------------------------


def test_negation_preserves_numeric_scalar_kind() -> None:
    op = UNARY_OPS["-"]
    assert op.resolve(INT) == INT
    assert op.resolve(FLOAT) == FLOAT


@pytest.mark.parametrize("element", NON_NUMERIC_ELEMENTS)
def test_negation_rejects_non_numeric(element: ElementType) -> None:
    assert UNARY_OPS["-"].resolve(element) is None


def test_not_resolves_only_bool() -> None:
    op = UNARY_OPS["not"]
    assert op.resolve(BOOL) == BOOL
    assert op.resolve(INT) is None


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
