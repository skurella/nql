import pytest

from nql.functions.declarations import (
    ListFunction,
    ScalarAggregateFunction,
    named_parameter,
    positional_parameter,
)
from nql.functions.signatures import Default, Parameter, PassedBy, Signature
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
                Signature(positional(operand=INT), INT, _fold),
                Signature(positional(operand=INT), FLOAT, _fold),
            ),
            optional_result=False,
            takes_error_elements=False,
        )


def test_an_aggregate_s_signature_names_its_parameter_as_the_aggregate_does() -> None:
    with pytest.raises(AssertionError, match="signature names"):
        ScalarAggregateFunction(
            "sum",
            signatures=(Signature(positional(element=INT), INT, _fold),),
            optional_result=False,
            takes_error_elements=False,
        )


def _list_function_declaring(*parameters: Parameter[None]) -> type[ListFunction]:
    return type("Declared", (ListFunction,), {"parameters": parameters})


def test_a_list_function_declaring_a_parameter_name_twice_is_rejected() -> None:
    with pytest.raises(AssertionError, match="repeat a name"):
        _list_function_declaring(positional_parameter("input"), positional_parameter("input"))


def test_a_list_function_declaring_a_positional_parameter_after_a_named_one_is_rejected() -> None:
    with pytest.raises(
        AssertionError, match="parameter 'input' is passed by position after one passed by name"
    ):
        _list_function_declaring(
            named_parameter("by", Default.ALL_FIELDS, "{status}"), positional_parameter("input")
        )


def test_a_list_function_declaring_a_named_parameter_without_a_default_is_rejected() -> None:
    with pytest.raises(AssertionError, match="passed by name and has no default"):
        _list_function_declaring(Parameter("by", None, PassedBy.NAME, None, None))
