import pytest

from nql.functions.kernels import BinaryOp, UnaryApply, UnaryOp
from nql.functions.signatures import Signature
from nql.types.default_catalog import FLOAT, INT
from nql.values import Value


def _add(a: Value, b: Value) -> Value:
    return None


def _negate(a: Value) -> Value:
    return None


def test_a_binary_operator_declaring_a_parameter_list_twice_is_rejected() -> None:
    with pytest.raises(AssertionError, match="declared twice"):
        BinaryOp(
            "+",
            (Signature((INT, INT), INT, _add), Signature((INT, INT), FLOAT, _add)),
            takes_null_and_error_elements=False,
        )


def test_a_unary_operator_declaring_a_parameter_list_twice_is_rejected() -> None:
    with pytest.raises(AssertionError, match="declared twice"):
        UnaryOp(
            "-",
            (Signature((INT,), INT, _negate), Signature((INT,), FLOAT, _negate)),
            takes_null_and_error_elements=False,
        )


def test_a_signature_declared_by_two_operators_is_rejected() -> None:
    signature: Signature[UnaryOp, UnaryApply] = Signature((INT,), INT, _negate)
    UnaryOp("-", (signature,), takes_null_and_error_elements=False)
    with pytest.raises(AssertionError, match="already declared by"):
        UnaryOp("-", (signature,), takes_null_and_error_elements=False)


def test_an_operator_binds_the_signatures_it_declares() -> None:
    signature: Signature[UnaryOp, UnaryApply] = Signature((INT,), INT, _negate)
    negate = UnaryOp("-", (signature,), takes_null_and_error_elements=False)
    assert signature.declared_by is negate
