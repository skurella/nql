import pytest

from nql.functions.kernels import ScalarApply, ScalarOp
from nql.functions.signatures import Signature
from nql.types.default_catalog import FLOAT, INT
from nql.values import Value
from tests.functions.signature_lookup import positional


def _add(a: Value, b: Value) -> Value:
    return None


def _negate(a: Value) -> Value:
    return None


def test_a_binary_operator_declaring_a_parameter_list_twice_is_rejected() -> None:
    with pytest.raises(AssertionError, match="declared twice"):
        ScalarOp(
            "+",
            (
                Signature(positional((INT, INT), ("left", "right")), INT, _add),
                Signature(positional((INT, INT), ("left", "right")), FLOAT, _add),
            ),
            takes_null_and_error_elements=False,
        )


def test_a_unary_operator_declaring_a_parameter_list_twice_is_rejected() -> None:
    with pytest.raises(AssertionError, match="declared twice"):
        ScalarOp(
            "-",
            (
                Signature(positional((INT,), ("operand",)), INT, _negate),
                Signature(positional((INT,), ("operand",)), FLOAT, _negate),
            ),
            takes_null_and_error_elements=False,
        )


def test_a_signature_declared_by_two_operators_is_rejected() -> None:
    signature: Signature[ScalarOp, ScalarApply] = Signature(
        positional((INT,), ("operand",)), INT, _negate
    )
    ScalarOp("-", (signature,), takes_null_and_error_elements=False)
    with pytest.raises(AssertionError, match="already declared by"):
        ScalarOp("-", (signature,), takes_null_and_error_elements=False)


def test_an_operator_binds_the_signatures_it_declares() -> None:
    signature: Signature[ScalarOp, ScalarApply] = Signature(
        positional((INT,), ("operand",)), INT, _negate
    )
    negate = ScalarOp("-", (signature,), takes_null_and_error_elements=False)
    assert signature.declared_by is negate


def test_a_scalar_op_takes_one_or_two_parameters() -> None:
    signature: Signature[ScalarOp, ScalarApply] = Signature(
        positional((INT, INT, INT), ("a", "b", "c")), INT, _negate
    )
    with pytest.raises(AssertionError, match=r"not one of \[1, 2\]"):
        ScalarOp("f", (signature,), takes_null_and_error_elements=False)
