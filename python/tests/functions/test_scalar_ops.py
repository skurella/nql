import pytest

from nql.functions.builtins import BINARY_OPS, UNARY_OPS
from nql.functions.kernels import (
    BinaryApply,
    BinaryOp,
    Signature,
    UnaryApply,
    UnaryOp,
    matching_signature,
)
from nql.types.default_catalog import FLOAT, INT, TEXT, TIMESTAMP
from nql.types.element import BOOL, ElementType, PrimitiveType, StructType
from nql.values import ErrorValue, Value

NON_NUMERIC_ELEMENTS: list[ElementType] = [
    TEXT,
    BOOL,
    TIMESTAMP,
    StructType(fields=()),
]


def _result(operator: BinaryOp | UnaryOp, *elements: ElementType) -> PrimitiveType | None:
    """The result element type of the signature declared for `elements`, or
    None."""
    signature = matching_signature(operator.signatures, elements)
    return None if signature is None else signature.result


def _binary_apply(symbol: str, left: ElementType, right: ElementType) -> BinaryApply:
    signature = matching_signature(BINARY_OPS[symbol].signatures, (left, right))
    assert signature is not None
    return signature.apply


def _unary_apply(symbol: str, operand: ElementType) -> UnaryApply:
    signature = matching_signature(UNARY_OPS[symbol].signatures, (operand,))
    assert signature is not None
    return signature.apply


# --- signatures: binary -------------------------------------------------------


@pytest.mark.parametrize("op_name", ["+", "-", "*", "%"])
def test_arithmetic_resolves_numeric_element_types(op_name: str) -> None:
    op = BINARY_OPS[op_name]
    assert _result(op, INT, INT) == INT
    assert _result(op, INT, FLOAT) == FLOAT
    assert _result(op, FLOAT, FLOAT) == FLOAT


def test_division_always_resolves_to_float() -> None:
    op = BINARY_OPS["/"]
    assert _result(op, INT, INT) == FLOAT
    assert _result(op, INT, FLOAT) == FLOAT
    assert _result(op, FLOAT, INT) == FLOAT
    assert _result(op, FLOAT, FLOAT) == FLOAT


def test_floor_division_resolves_only_ints() -> None:
    op = BINARY_OPS["//"]
    assert _result(op, INT, INT) == INT
    assert _result(op, INT, FLOAT) is None
    assert _result(op, FLOAT, INT) is None
    assert _result(op, FLOAT, FLOAT) is None


@pytest.mark.parametrize("op_name", ["+", "-", "*", "/", "//", "%", "<", "<=", ">", ">="])
@pytest.mark.parametrize("element", NON_NUMERIC_ELEMENTS)
def test_arithmetic_and_ordering_reject_non_numeric(op_name: str, element: ElementType) -> None:
    assert _result(BINARY_OPS[op_name], element, INT) is None
    assert _result(BINARY_OPS[op_name], INT, element) is None


@pytest.mark.parametrize("op_name", ["<", "<=", ">", ">="])
def test_ordering_resolves_to_bool(op_name: str) -> None:
    assert _result(BINARY_OPS[op_name], INT, FLOAT) == BOOL


@pytest.mark.parametrize("op_name", ["=", "!="])
def test_equality_resolves_same_scalar_kind_or_two_numbers(op_name: str) -> None:
    op = BINARY_OPS[op_name]
    assert _result(op, TEXT, TEXT) == BOOL
    assert _result(op, BOOL, BOOL) == BOOL
    assert _result(op, INT, FLOAT) == BOOL
    assert _result(op, TEXT, INT) is None
    assert _result(op, TIMESTAMP, TIMESTAMP) is None
    assert _result(op, StructType(fields=()), StructType(fields=())) is None


@pytest.mark.parametrize("op_name", ["and", "or"])
def test_and_or_resolve_only_bools(op_name: str) -> None:
    op = BINARY_OPS[op_name]
    assert _result(op, BOOL, BOOL) == BOOL
    assert _result(op, BOOL, INT) is None


# --- signatures: unary -----------------------------------------------------------


def test_negation_preserves_numeric_scalar_kind() -> None:
    op = UNARY_OPS["-"]
    assert _result(op, INT) == INT
    assert _result(op, FLOAT) == FLOAT


@pytest.mark.parametrize("element", NON_NUMERIC_ELEMENTS)
def test_negation_rejects_non_numeric(element: ElementType) -> None:
    assert _result(UNARY_OPS["-"], element) is None


def test_not_resolves_only_bool() -> None:
    op = UNARY_OPS["not"]
    assert _result(op, BOOL) == BOOL
    assert _result(op, INT) is None


# --- apply: error values ------------------------------------------------------


def test_failing_operator_gives_error_value() -> None:
    floor_divide = _binary_apply("//", INT, INT)
    assert floor_divide([1, 2], [1, 0]) == [1, ErrorValue("division by zero")]


def test_error_value_operand_wins_over_null() -> None:
    error = ErrorValue("division by zero")
    add = _binary_apply("+", INT, INT)
    assert add(None, error) == error
    assert add(error, None) == error
    assert _unary_apply("-", INT)(error) == error


@pytest.mark.parametrize(("op_name", "deciding"), [("and", False), ("or", True)])
def test_deciding_side_drops_error_on_either_side(op_name: str, deciding: bool) -> None:
    error = ErrorValue("division by zero")
    apply = _binary_apply(op_name, BOOL, BOOL)
    assert apply(deciding, error) is deciding
    assert apply(error, deciding) is deciding
    assert apply(not deciding, error) == error
    assert apply(error, not deciding) == error
    assert apply(None, error) == error


# --- signatures: declared once ------------------------------------------------


def test_an_operator_declaring_a_parameter_list_twice_is_rejected() -> None:
    def add(a: Value, b: Value) -> Value:
        return None

    with pytest.raises(AssertionError, match="declared twice"):
        BinaryOp("+", (Signature((INT, INT), INT, add), Signature((INT, INT), FLOAT, add)))
