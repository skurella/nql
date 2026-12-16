import pytest

from nql.functions.declarations import (
    GroupFunction,
    ListFunction,
    ScalarAggregateFunction,
    ScalarFunction,
    named_parameter,
    positional_parameter,
)
from nql.functions.default_catalog import FUNCTION_CATALOG
from nql.functions.signatures import Default, Parameter, PassedBy, Signature
from nql.types.default_catalog import FLOAT, INT
from nql.values import Value
from tests.functions.signature_lookup import positional


def _fold(values: list[Value]) -> Value:
    return None


def _negate(operand: Value) -> Value:
    return None


def _add(left: Value, right: Value) -> Value:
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


def test_a_scalar_function_naming_the_parameters_of_signatures_differently_is_rejected() -> None:
    with pytest.raises(AssertionError, match="name them differently"):
        ScalarFunction(
            "+",
            signatures=(
                Signature(positional(left=INT, right=INT), INT, _add),
                Signature(positional(a=FLOAT, b=FLOAT), FLOAT, _add),
            ),
            takes_null_and_error_elements=False,
        )


def test_a_scalar_function_gives_the_parameters_of_its_signatures_by_count_without_types() -> None:
    function = ScalarFunction(
        "-",
        signatures=(
            Signature(positional(operand=INT), INT, _negate),
            Signature(positional(left=INT, right=INT), INT, _add),
            Signature(positional(left=FLOAT, right=FLOAT), FLOAT, _add),
        ),
        takes_null_and_error_elements=False,
    )
    assert function.signatures_parameters() == {
        1: (positional_parameter("operand"),),
        2: (positional_parameter("left"), positional_parameter("right")),
    }


def test_a_list_function_gives_its_parameters_by_their_number_passed_by_position() -> None:
    function = FUNCTION_CATALOG.function("group")
    assert function is not None
    assert function.signatures_parameters() == {1: GroupFunction.parameters}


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
