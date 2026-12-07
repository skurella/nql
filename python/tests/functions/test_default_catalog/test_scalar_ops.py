import pytest

from nql.errors import ExecutionError
from nql.functions import default_catalog
from nql.functions.default_catalog import FUNCTION_CATALOG
from nql.functions.kernels import BinaryOp, UnaryOp
from nql.functions.signatures import (
    NoSignature,
    SignatureChoice,
    choose_signature,
)
from nql.types.default_catalog import FLOAT, INT, TEXT, TIMESTAMP, TYPE_CATALOG
from nql.types.element import BOOL, ElementType, PrimitiveType, StructType
from tests.functions.function_catalog_lookups import binary_apply, operator_result, unary_apply

NON_NUMERIC_ELEMENTS: list[ElementType] = [
    TEXT,
    BOOL,
    TIMESTAMP,
    StructType(fields=()),
]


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


# --- signatures: binary -------------------------------------------------------


@pytest.mark.parametrize("op_name", ["+", "-", "*", "%"])
def test_arithmetic_resolves_numeric_element_types(op_name: str) -> None:
    op = FUNCTION_CATALOG.binary_operator(op_name)
    assert operator_result(op, INT, INT) == INT
    assert operator_result(op, FLOAT, FLOAT) == FLOAT


def test_division_always_resolves_to_float() -> None:
    op = FUNCTION_CATALOG.binary_operator("/")
    assert operator_result(op, INT, INT) == FLOAT
    assert operator_result(op, FLOAT, FLOAT) == FLOAT


@pytest.mark.parametrize("op_name", ["+", "-", "*", "/", "%", "<", "<=", ">", ">=", "=", "!="])
def test_no_operator_declares_an_int_float_mix(op_name: str) -> None:
    op = FUNCTION_CATALOG.binary_operator(op_name)
    assert operator_result(op, INT, FLOAT) is None
    assert operator_result(op, FLOAT, INT) is None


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
    assert operator_result(op, INT, INT) == INT
    assert operator_result(op, INT, FLOAT) is None
    assert operator_result(op, FLOAT, INT) is None
    assert operator_result(op, FLOAT, FLOAT) is None
    assert _chosen(op, INT, FLOAT) is NoSignature.NONE_FITS


@pytest.mark.parametrize("op_name", ["+", "-", "*", "/", "//", "%", "<", "<=", ">", ">="])
@pytest.mark.parametrize("element", NON_NUMERIC_ELEMENTS)
def test_arithmetic_and_ordering_reject_non_numeric(op_name: str, element: ElementType) -> None:
    assert operator_result(FUNCTION_CATALOG.binary_operator(op_name), element, INT) is None
    assert operator_result(FUNCTION_CATALOG.binary_operator(op_name), INT, element) is None


@pytest.mark.parametrize("op_name", ["<", "<=", ">", ">="])
def test_ordering_resolves_to_bool(op_name: str) -> None:
    assert operator_result(FUNCTION_CATALOG.binary_operator(op_name), INT, INT) == BOOL
    assert operator_result(FUNCTION_CATALOG.binary_operator(op_name), FLOAT, FLOAT) == BOOL


@pytest.mark.parametrize("op_name", ["=", "!="])
def test_equality_resolves_same_scalar_kind(op_name: str) -> None:
    op = FUNCTION_CATALOG.binary_operator(op_name)
    assert operator_result(op, TEXT, TEXT) == BOOL
    assert operator_result(op, BOOL, BOOL) == BOOL
    assert operator_result(op, INT, INT) == BOOL
    assert operator_result(op, FLOAT, FLOAT) == BOOL
    assert operator_result(op, TEXT, INT) is None
    assert operator_result(op, TIMESTAMP, TIMESTAMP) is None
    assert operator_result(op, StructType(fields=()), StructType(fields=())) is None


# --- signatures: unary --------------------------------------------------------


def test_negation_preserves_numeric_scalar_kind() -> None:
    op = FUNCTION_CATALOG.unary_operator("-")
    assert operator_result(op, INT) == INT
    assert operator_result(op, FLOAT) == FLOAT


@pytest.mark.parametrize("element", NON_NUMERIC_ELEMENTS)
def test_negation_rejects_non_numeric(element: ElementType) -> None:
    assert operator_result(FUNCTION_CATALOG.unary_operator("-"), element) is None


# --- apply: failures ---------------------------------------------------------


def test_a_failing_operator_raises() -> None:
    """The executor turns the raise into an error value."""
    floor_divide = binary_apply("//", INT, INT)
    assert floor_divide(7, 2) == 3
    with pytest.raises(ExecutionError, match="division by zero"):
        floor_divide(1, 0)


def test_no_operator_takes_null_and_error_elements() -> None:
    for operator in (*default_catalog.BINARY_OPS.values(), *default_catalog.UNARY_OPS.values()):
        assert not operator.takes_null_and_error_elements, operator.name


# --- apply: one implementation per signature ----------------------------------


def test_an_implementation_takes_only_its_signature_s_values() -> None:
    """An operand the LQP builder did not cast fails loudly."""
    with pytest.raises(AssertionError, match="1 is not a value of float"):
        binary_apply("+", FLOAT, FLOAT)(1, 0.5)
    with pytest.raises(AssertionError, match="0.5 is not a value of int"):
        binary_apply("<", INT, INT)(1, 0.5)
    with pytest.raises(AssertionError, match="True is not a value of int"):
        unary_apply("-", INT)(True)


def test_int_division_stays_exact() -> None:
    assert binary_apply("/", INT, INT)(9007199254740993, 3) == 3002399751580331.0
