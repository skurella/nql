import pytest

from nql.functions.default_catalog import FUNCTION_CATALOG
from nql.functions.kernels import BinaryApply, BinaryOp, UnaryApply, UnaryOp
from nql.functions.signatures import (
    NoSignature,
    SignatureChoice,
    choose_signature,
)
from nql.types.default_catalog import FLOAT, INT, TEXT, TIMESTAMP, TYPE_CATALOG
from nql.types.element import BOOL, ElementType, PrimitiveType, StructType
from nql.values import ErrorValue
from tests.declared_signatures import declared_signature

NON_NUMERIC_ELEMENTS: list[ElementType] = [
    TEXT,
    BOOL,
    TIMESTAMP,
    StructType(fields=()),
]


def _result(operator: BinaryOp | UnaryOp, *elements: ElementType) -> PrimitiveType | None:
    """The result element type of the signature declared for `elements`, or
    None."""
    signature = declared_signature(operator.signatures, elements)
    return None if signature is None else signature.result


def _chosen(
    operator: BinaryOp | UnaryOp, *elements: ElementType
) -> tuple[tuple[PrimitiveType, ...], tuple[str | None, ...]] | NoSignature:
    """The parameters of the signature chosen for `elements` with the default
    type catalog, and per argument the name of the type it is converted to."""
    match choose_signature(operator.signatures, elements, TYPE_CATALOG):
        case SignatureChoice(signature=signature, conversions=conversions):
            converted_to = tuple(
                None if conversion is None else conversion.target.name for conversion in conversions
            )
            return signature.parameters, converted_to
        case NoSignature() as no_signature:
            return no_signature


def _binary_apply(name: str, left: ElementType, right: ElementType) -> BinaryApply:
    signature = declared_signature(FUNCTION_CATALOG.binary_operator(name).signatures, (left, right))
    assert signature is not None
    return signature.apply


def _unary_apply(name: str, operand: ElementType) -> UnaryApply:
    signature = declared_signature(FUNCTION_CATALOG.unary_operator(name).signatures, (operand,))
    assert signature is not None
    return signature.apply


# --- signatures: binary -------------------------------------------------------


@pytest.mark.parametrize("op_name", ["+", "-", "*", "%"])
def test_arithmetic_resolves_numeric_element_types(op_name: str) -> None:
    op = FUNCTION_CATALOG.binary_operator(op_name)
    assert _result(op, INT, INT) == INT
    assert _result(op, FLOAT, FLOAT) == FLOAT


def test_division_always_resolves_to_float() -> None:
    op = FUNCTION_CATALOG.binary_operator("/")
    assert _result(op, INT, INT) == FLOAT
    assert _result(op, FLOAT, FLOAT) == FLOAT


@pytest.mark.parametrize("op_name", ["+", "-", "*", "/", "%", "<", "<=", ">", ">=", "=", "!="])
def test_no_operator_declares_an_int_float_mix(op_name: str) -> None:
    op = FUNCTION_CATALOG.binary_operator(op_name)
    assert _result(op, INT, FLOAT) is None
    assert _result(op, FLOAT, INT) is None


@pytest.mark.parametrize("op_name", ["+", "-", "*", "/", "%", "<", "<=", ">", ">=", "=", "!="])
def test_an_int_beside_a_float_is_converted(op_name: str) -> None:
    op = FUNCTION_CATALOG.binary_operator(op_name)
    assert _chosen(op, INT, FLOAT) == ((FLOAT, FLOAT), ("float", None))
    assert _chosen(op, FLOAT, INT) == ((FLOAT, FLOAT), (None, "float"))


@pytest.mark.parametrize("op_name", ["+", "-", "*", "/", "%", "<", "<=", ">", ">=", "=", "!="])
def test_two_ints_take_the_int_signature(op_name: str) -> None:
    op = FUNCTION_CATALOG.binary_operator(op_name)
    assert _chosen(op, INT, INT) == ((INT, INT), (None, None))


def test_floor_division_resolves_only_ints() -> None:
    op = FUNCTION_CATALOG.binary_operator("//")
    assert _result(op, INT, INT) == INT
    assert _result(op, INT, FLOAT) is None
    assert _result(op, FLOAT, INT) is None
    assert _result(op, FLOAT, FLOAT) is None
    assert _chosen(op, INT, FLOAT) is NoSignature.NONE_FITS


@pytest.mark.parametrize("op_name", ["+", "-", "*", "/", "//", "%", "<", "<=", ">", ">="])
@pytest.mark.parametrize("element", NON_NUMERIC_ELEMENTS)
def test_arithmetic_and_ordering_reject_non_numeric(op_name: str, element: ElementType) -> None:
    assert _result(FUNCTION_CATALOG.binary_operator(op_name), element, INT) is None
    assert _result(FUNCTION_CATALOG.binary_operator(op_name), INT, element) is None


@pytest.mark.parametrize("op_name", ["<", "<=", ">", ">="])
def test_ordering_resolves_to_bool(op_name: str) -> None:
    assert _result(FUNCTION_CATALOG.binary_operator(op_name), INT, INT) == BOOL
    assert _result(FUNCTION_CATALOG.binary_operator(op_name), FLOAT, FLOAT) == BOOL


@pytest.mark.parametrize("op_name", ["=", "!="])
def test_equality_resolves_same_scalar_kind(op_name: str) -> None:
    op = FUNCTION_CATALOG.binary_operator(op_name)
    assert _result(op, TEXT, TEXT) == BOOL
    assert _result(op, BOOL, BOOL) == BOOL
    assert _result(op, INT, INT) == BOOL
    assert _result(op, FLOAT, FLOAT) == BOOL
    assert _result(op, TEXT, INT) is None
    assert _result(op, TIMESTAMP, TIMESTAMP) is None
    assert _result(op, StructType(fields=()), StructType(fields=())) is None


@pytest.mark.parametrize("op_name", ["and", "or"])
def test_and_or_resolve_only_bools(op_name: str) -> None:
    op = FUNCTION_CATALOG.binary_operator(op_name)
    assert _result(op, BOOL, BOOL) == BOOL
    assert _result(op, BOOL, INT) is None


# --- signatures: unary --------------------------------------------------------


def test_negation_preserves_numeric_scalar_kind() -> None:
    op = FUNCTION_CATALOG.unary_operator("-")
    assert _result(op, INT) == INT
    assert _result(op, FLOAT) == FLOAT


@pytest.mark.parametrize("element", NON_NUMERIC_ELEMENTS)
def test_negation_rejects_non_numeric(element: ElementType) -> None:
    assert _result(FUNCTION_CATALOG.unary_operator("-"), element) is None


def test_not_resolves_only_bool() -> None:
    op = FUNCTION_CATALOG.unary_operator("not")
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


# --- apply: one implementation per signature ----------------------------------


def test_an_implementation_takes_only_its_signature_s_values() -> None:
    """An operand the LQP builder did not cast fails loudly."""
    with pytest.raises(AssertionError, match="1 is not a value of float"):
        _binary_apply("+", FLOAT, FLOAT)(1, 0.5)
    with pytest.raises(AssertionError, match="0.5 is not a value of int"):
        _binary_apply("<", INT, INT)(1, 0.5)
    with pytest.raises(AssertionError, match="True is not a value of int"):
        _unary_apply("-", INT)(True)


def test_int_division_stays_exact() -> None:
    assert _binary_apply("/", INT, INT)(9007199254740993, 3) == 3002399751580331.0
