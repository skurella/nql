import pytest

from nql.functions.declarations import ScalarAggregateFunction
from nql.functions.signatures import Signature
from nql.types.default_catalog import FLOAT, INT
from nql.values import Value
from tests.functions.signature_lookup import positional


def _fold(values: list[Value]) -> Value:
    return None


def test_an_aggregate_declaring_an_element_type_twice_is_rejected() -> None:
    with pytest.raises(AssertionError, match="declared twice"):
        ScalarAggregateFunction(
            "sum",
            signatures=(
                Signature(positional((INT,), ("operand",)), INT, _fold),
                Signature(positional((INT,), ("operand",)), FLOAT, _fold),
            ),
            optional_result=False,
            takes_error_elements=False,
        )


def test_an_aggregate_s_signature_names_its_parameter_as_the_aggregate_does() -> None:
    with pytest.raises(AssertionError, match="signature names"):
        ScalarAggregateFunction(
            "sum",
            signatures=(Signature(positional((INT,), ("element",)), INT, _fold),),
            optional_result=False,
            takes_error_elements=False,
        )
