import pytest

from nql.functions.kernels import BinaryOp, Signature, UnaryOp, check_signatures
from nql.types.default_catalog import FLOAT, INT
from nql.values import Value


def _add(a: Value, b: Value) -> Value:
    return None


def _negate(a: Value) -> Value:
    return None


def test_a_signature_with_the_wrong_number_of_parameters_is_rejected() -> None:
    with pytest.raises(AssertionError, match=r"takes 1 parameter\(s\), not 2"):
        check_signatures("+", (Signature((INT,), INT, _negate),), 2)


def test_a_binary_operator_declaring_a_parameter_list_twice_is_rejected() -> None:
    with pytest.raises(AssertionError, match="declared twice"):
        BinaryOp("+", (Signature((INT, INT), INT, _add), Signature((INT, INT), FLOAT, _add)))


def test_a_unary_operator_declaring_a_parameter_list_twice_is_rejected() -> None:
    with pytest.raises(AssertionError, match="declared twice"):
        UnaryOp("-", (Signature((INT,), INT, _negate), Signature((INT,), FLOAT, _negate)))
