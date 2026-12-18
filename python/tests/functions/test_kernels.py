import pytest

from nql.functions.kernels import Aggregate, ScalarOp, ScalarSignature
from nql.functions.patterns import ListPattern
from nql.functions.signatures import Signature
from nql.types.default_catalog import FLOAT, INT
from nql.values import Value
from tests.functions.signature_lookup import positional


def _add(a: Value, b: Value) -> Value:
    return None


def _negate(a: Value) -> Value:
    return None


def _fold(values: list[Value]) -> Value:
    return None


def test_a_binary_operator_declaring_a_parameter_list_twice_is_rejected() -> None:
    with pytest.raises(AssertionError, match="declared twice"):
        ScalarOp(
            "+",
            (
                Signature(positional(left=INT, right=INT), INT, _add),
                Signature(positional(left=INT, right=INT), FLOAT, _add),
            ),
            takes_null_and_error_elements=False,
        )


def test_a_unary_operator_declaring_a_parameter_list_twice_is_rejected() -> None:
    with pytest.raises(AssertionError, match="declared twice"):
        ScalarOp(
            "-",
            (
                Signature(positional(operand=INT), INT, _negate),
                Signature(positional(operand=INT), FLOAT, _negate),
            ),
            takes_null_and_error_elements=False,
        )


def test_a_signature_declared_by_two_operators_is_rejected() -> None:
    signature: ScalarSignature = Signature(positional(operand=INT), INT, _negate)
    ScalarOp("-", (signature,), takes_null_and_error_elements=False)
    with pytest.raises(AssertionError, match="already declared by"):
        ScalarOp("-", (signature,), takes_null_and_error_elements=False)


def test_an_operator_binds_the_signatures_it_declares() -> None:
    signature: ScalarSignature = Signature(positional(operand=INT), INT, _negate)
    negate = ScalarOp("-", (signature,), takes_null_and_error_elements=False)
    assert signature.declared_by is negate


def test_a_scalar_op_takes_one_or_more_parameters() -> None:
    signature: ScalarSignature = Signature(positional(a=INT, b=INT, c=INT), INT, _negate)
    assert ScalarOp("f", (signature,), takes_null_and_error_elements=False).signatures == (
        signature,
    )


def test_a_scalar_op_without_parameters_is_rejected() -> None:
    signature: ScalarSignature = Signature((), INT, _negate)
    with pytest.raises(AssertionError, match=r"takes 0 parameter\(s\), fewer than 1"):
        ScalarOp("f", (signature,), takes_null_and_error_elements=False)


def test_an_aggregate_takes_one_list_parameter() -> None:
    with pytest.raises(AssertionError, match="more than 1"):
        Aggregate(
            "f",
            (Signature(positional(a=ListPattern(INT), b=ListPattern(INT)), INT, _fold),),
            takes_error_elements=False,
        )


def test_an_aggregate_declaring_a_parameter_list_twice_is_rejected() -> None:
    with pytest.raises(AssertionError, match="declared twice"):
        Aggregate(
            "sum",
            (
                Signature(positional(operand=ListPattern(INT)), INT, _fold),
                Signature(positional(operand=ListPattern(INT)), FLOAT, _fold),
            ),
            takes_error_elements=False,
        )


def test_an_aggregate_s_signature_names_its_parameter_operand() -> None:
    with pytest.raises(AssertionError, match="signature names"):
        Aggregate(
            "sum",
            (Signature(positional(element=ListPattern(INT)), INT, _fold),),
            takes_error_elements=False,
        )
