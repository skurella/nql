import math
from collections.abc import Callable

import pytest

from nql.errors import ExecutionError
from nql.functions import default_catalog
from nql.functions.declarations import ScalarFunction
from nql.functions.default_catalog import SCALAR_FUNCTIONS
from nql.functions.kernels import ScalarSignature
from nql.types.default_catalog import FLOAT, INT, TEXT, TIMESTAMP, TYPE_CATALOG
from nql.types.element import BOOL, TYPE, ElementType, PrimitiveType, StructType
from nql.types.type import NqlType, element_kind
from nql.values import ErrorValue, TypeValue, Value
from tests.functions.signature_lookup import declared_apply, declared_result

NON_NUMERIC_ELEMENTS: list[ElementType] = [
    TEXT,
    BOOL,
    TIMESTAMP,
    StructType(fields=()),
]


def _chosen(
    operator: ScalarFunction, *elements: ElementType
) -> tuple[tuple[ElementType, ...], tuple[str | None, ...]] | str:
    """The parameters of the signature `operator` gives for `elements`, not
    optional, with the default type catalog, and per argument the name of
    the type it is converted to; or the message saying why there is none."""
    arguments = tuple(NqlType(element, optional=False) for element in elements)
    match operator.signature_for(arguments, TYPE_CATALOG):
        case ScalarSignature(parameters=parameters):
            kinds = tuple(element_kind(parameter) for parameter in parameters)
            converted_to = tuple(
                None if kind == element else _name(kind)
                for kind, element in zip(kinds, elements, strict=True)
            )
            return kinds, converted_to
        case str(message):
            return message


def _name(kind: ElementType) -> str:
    assert isinstance(kind, PrimitiveType)
    return kind.name


def _binary_apply(name: str, left: ElementType, right: ElementType) -> Callable[..., Value]:
    return declared_apply(SCALAR_FUNCTIONS[name], left, right)


def _unary_apply(name: str, operand: ElementType) -> Callable[..., Value]:
    return declared_apply(SCALAR_FUNCTIONS[name], operand)


# --- signatures: binary -------------------------------------------------------


@pytest.mark.parametrize("op_name", ["+", "-", "*", "%"])
def test_arithmetic_resolves_numeric_element_types(op_name: str) -> None:
    op = SCALAR_FUNCTIONS[op_name]
    assert declared_result(op, INT, INT) == INT
    assert declared_result(op, FLOAT, FLOAT) == FLOAT


def test_division_always_resolves_to_float() -> None:
    op = SCALAR_FUNCTIONS["/"]
    assert declared_result(op, INT, INT) == FLOAT
    assert declared_result(op, FLOAT, FLOAT) == FLOAT


@pytest.mark.parametrize("op_name", ["+", "-", "*", "/", "%"])
def test_no_operator_declares_an_int_float_mix(op_name: str) -> None:
    op = SCALAR_FUNCTIONS[op_name]
    assert declared_result(op, INT, FLOAT) is None
    assert declared_result(op, FLOAT, INT) is None


@pytest.mark.parametrize("op_name", ["+", "-", "*", "/", "%", "<", "<=", ">", ">=", "=", "!="])
def test_an_int_beside_a_float_is_converted(op_name: str) -> None:
    op = SCALAR_FUNCTIONS[op_name]
    assert _chosen(op, INT, FLOAT) == ((FLOAT, FLOAT), ("float", None))
    assert _chosen(op, FLOAT, INT) == ((FLOAT, FLOAT), (None, "float"))


@pytest.mark.parametrize("op_name", ["+", "-", "*", "/", "%", "<", "<=", ">", ">=", "=", "!="])
def test_two_ints_take_the_int_signature(op_name: str) -> None:
    assert _chosen(SCALAR_FUNCTIONS[op_name], INT, INT) == (
        (INT, INT),
        (None, None),
    )


def test_floor_division_resolves_only_ints() -> None:
    op = SCALAR_FUNCTIONS["//"]
    assert declared_result(op, INT, INT) == INT
    assert declared_result(op, INT, FLOAT) is None
    assert declared_result(op, FLOAT, INT) is None
    assert declared_result(op, FLOAT, FLOAT) is None
    assert _chosen(op, INT, FLOAT) == "operator '//' not supported for these types"


@pytest.mark.parametrize("op_name", ["+", "-", "*", "/", "//", "%"])
@pytest.mark.parametrize("element", NON_NUMERIC_ELEMENTS)
def test_arithmetic_rejects_non_numeric(op_name: str, element: ElementType) -> None:
    assert declared_result(SCALAR_FUNCTIONS[op_name], element, INT) is None
    assert declared_result(SCALAR_FUNCTIONS[op_name], INT, element) is None


ORDERED_ELEMENTS: list[PrimitiveType] = [INT, FLOAT, TEXT, BOOL, TIMESTAMP]


@pytest.mark.parametrize("op_name", ["<", "<=", ">", ">=", "=", "!="])
@pytest.mark.parametrize("element", ORDERED_ELEMENTS)
def test_comparisons_take_two_values_of_one_ordered_primitive(
    op_name: str, element: PrimitiveType
) -> None:
    assert _chosen(SCALAR_FUNCTIONS[op_name], element, element) == (
        (element, element),
        (None, None),
    )


@pytest.mark.parametrize("op_name", ["<", "<=", ">", ">=", "=", "!="])
@pytest.mark.parametrize(
    ("left", "right"),
    [(TEXT, INT), (BOOL, INT), (TIMESTAMP, TEXT), (TYPE, TYPE), (TYPE, INT)],
)
def test_comparisons_reject_other_pairs(
    op_name: str, left: PrimitiveType, right: PrimitiveType
) -> None:
    assert _chosen(SCALAR_FUNCTIONS[op_name], left, right) == (
        f"operator '{op_name}' not supported for these types"
    )


def _compared(op_name: str, element: PrimitiveType, left: Value, right: Value) -> Value:
    """`left op_name right`, two present values of `element`."""
    argument = NqlType(element, optional=False)
    signature = SCALAR_FUNCTIONS[op_name].signature_for((argument, argument), TYPE_CATALOG)
    assert isinstance(signature, ScalarSignature)
    assert signature.result == NqlType(BOOL, optional=False)
    return signature.apply(left, right)


@pytest.mark.parametrize(
    ("element", "smaller", "larger"),
    [
        (INT, -3, 2),
        (FLOAT, -0.5, 2.5),
        (FLOAT, math.inf, math.nan),
        (FLOAT, -math.inf, math.inf),
        (TEXT, "Z", "a"),
        (TEXT, "", "a"),
        (BOOL, False, True),
        (TIMESTAMP, "2024-01-01T00:00:00Z", "2024-06-01T00:00:00Z"),
    ],
)
def test_comparisons_follow_the_type_catalog_s_order(
    element: PrimitiveType, smaller: Value, larger: Value
) -> None:
    results = {
        op_name: (
            _compared(op_name, element, smaller, larger),
            _compared(op_name, element, larger, smaller),
            _compared(op_name, element, smaller, smaller),
        )
        for op_name in ("<", "<=", ">", ">=", "=", "!=")
    }
    assert results == {
        "<": (True, False, False),
        "<=": (True, False, True),
        ">": (False, True, False),
        ">=": (False, True, True),
        "=": (False, False, True),
        "!=": (True, True, False),
    }


def test_nan_equals_itself_and_zero_its_negative() -> None:
    assert _compared("=", FLOAT, math.nan, math.nan) is True
    assert _compared("!=", FLOAT, math.nan, math.nan) is False
    assert _compared("<=", FLOAT, math.nan, math.nan) is True
    assert _compared("=", FLOAT, 0.0, -0.0) is True


@pytest.mark.parametrize("op_name", ["and", "or"])
def test_and_or_resolve_only_bools(op_name: str) -> None:
    op = SCALAR_FUNCTIONS[op_name]
    assert declared_result(op, BOOL, BOOL) == BOOL
    assert declared_result(op, BOOL, INT) is None


# --- signatures: unary --------------------------------------------------------


def test_negation_preserves_numeric_scalar_kind() -> None:
    op = SCALAR_FUNCTIONS["-"]
    assert declared_result(op, INT) == INT
    assert declared_result(op, FLOAT) == FLOAT


@pytest.mark.parametrize("element", NON_NUMERIC_ELEMENTS)
def test_negation_rejects_non_numeric(element: ElementType) -> None:
    assert declared_result(SCALAR_FUNCTIONS["-"], element) is None


def test_not_resolves_only_bool() -> None:
    op = SCALAR_FUNCTIONS["not"]
    assert declared_result(op, BOOL) == BOOL
    assert declared_result(op, INT) is None


def test_optional_type_resolves_only_types() -> None:
    op = SCALAR_FUNCTIONS["?"]
    assert declared_result(op, TYPE) == TYPE
    assert declared_result(op, INT) is None


def test_optional_type_of_a_type_and_of_an_optional_type() -> None:
    optional = _unary_apply("?", TYPE)
    assert optional(TypeValue(INT, optional=False)) == TypeValue(INT, optional=True)
    with pytest.raises(ExecutionError, match="type 'int\\?' is already optional"):
        optional(TypeValue(INT, optional=True))


# --- apply: failures and null and error elements ------------------------------


def test_a_failing_operator_raises() -> None:
    """The executor turns the raise into an error value."""
    floor_divide = _binary_apply("//", INT, INT)
    assert floor_divide(7, 2) == 3
    with pytest.raises(ExecutionError, match="division by zero"):
        floor_divide(1, 0)


def test_only_and_and_or_take_null_and_error_elements() -> None:
    functions = default_catalog.SCALAR_FUNCTIONS.values()
    takers = {function.name for function in functions if function.takes_null_and_error_elements}
    assert takers == {"and", "or"}


@pytest.mark.parametrize(("op_name", "deciding"), [("and", False), ("or", True)])
def test_deciding_side_decides_over_null_and_error_values(op_name: str, deciding: bool) -> None:
    error = ErrorValue("division by zero")
    apply = _binary_apply(op_name, BOOL, BOOL)
    assert apply(deciding, error) is deciding
    assert apply(error, deciding) is deciding
    assert apply(not deciding, error) == error
    assert apply(error, not deciding) == error
    assert apply(None, error) == error
    assert apply(None, deciding) is deciding
    assert apply(deciding, None) is deciding
    assert apply(None, not deciding) is None
    assert apply(None, None) is None


# --- apply: one implementation per signature ----------------------------------


def test_an_implementation_takes_only_its_signature_s_values() -> None:
    """An operand the LQP builder did not cast fails loudly."""
    with pytest.raises(AssertionError, match="1 is not a value of float"):
        _binary_apply("+", FLOAT, FLOAT)(1, 0.5)
    with pytest.raises(AssertionError, match="0.5 is not a value of int"):
        _compared("<", INT, 1, 0.5)
    with pytest.raises(AssertionError, match="1 is not a value of bool"):
        _compared("=", BOOL, True, 1)
    with pytest.raises(AssertionError, match="True is not a value of int"):
        _unary_apply("-", INT)(True)


def test_int_division_stays_exact() -> None:
    assert _binary_apply("/", INT, INT)(9007199254740993, 3) == 3002399751580331.0


def test_timestamps_compare_in_time_order_whatever_their_offset() -> None:
    # 01:00 at +02:00 is 23:00 the day before in UTC.
    assert _compared("<", TIMESTAMP, "2024-01-01T01:00:00+02:00", "2024-01-01T00:30:00Z") is True
    assert _compared("=", TIMESTAMP, "2024-01-01T00:00:00Z", "2024-01-01T00:00:00+00:00") is True
    assert _compared("=", TIMESTAMP, "2024-01-01T00:00:00.000Z", "2024-01-01T00:00:00Z") is True
    # One without an offset is in UTC.
    assert _compared("=", TIMESTAMP, "2024-01-01T00:00:00", "2024-01-01T00:00:00Z") is True
