import pytest

from nql.functions.declarations import DeclaredScalarFunction, ScalarAggregateFunction
from nql.functions.default_catalog import SCALAR_FUNCTIONS
from nql.functions.kernels import ScalarSignature
from nql.functions.signatures import Signature
from nql.types.catalog import Comparison
from nql.types.default_catalog import FLOAT, INT, TYPE_CATALOG, DefaultTypeCatalog
from nql.types.element import BOOL, FieldDef, PrimitiveType, StructType
from nql.types.type import NqlType
from nql.values import Value


def _fold(values: list[Value]) -> Value:
    return None


def _add(a: Value, b: Value) -> Value:
    return None


def _negate(a: Value) -> Value:
    return None


def test_a_binary_scalar_function_declaring_a_parameter_list_twice_is_rejected() -> None:
    with pytest.raises(AssertionError, match="declared twice"):
        DeclaredScalarFunction(
            "+",
            (
                Signature((INT, INT), INT, _add, parameter_names=("left", "right")),
                Signature((INT, INT), FLOAT, _add, parameter_names=("left", "right")),
            ),
            takes_null_and_error_elements=False,
        )


def test_a_unary_scalar_function_declaring_a_parameter_list_twice_is_rejected() -> None:
    with pytest.raises(AssertionError, match="declared twice"):
        DeclaredScalarFunction(
            "-",
            (
                Signature((INT,), INT, _negate, parameter_names=("operand",)),
                Signature((INT,), FLOAT, _negate, parameter_names=("operand",)),
            ),
            takes_null_and_error_elements=False,
        )


def test_a_declared_scalar_function_takes_one_or_two_parameters() -> None:
    with pytest.raises(AssertionError, match=r"not one of \[1, 2\]"):
        DeclaredScalarFunction(
            "f",
            (Signature((INT, INT, INT), INT, _negate, parameter_names=("a", "b", "c")),),
            takes_null_and_error_elements=False,
        )


def _minus() -> DeclaredScalarFunction:
    return DeclaredScalarFunction(
        "-",
        (
            Signature((INT,), INT, _negate, parameter_names=("operand",)),
            Signature((FLOAT, FLOAT), FLOAT, _add, parameter_names=("left", "right")),
        ),
        takes_null_and_error_elements=False,
    )


def test_a_declared_scalar_function_s_arities_are_its_signatures_parameter_counts() -> None:
    assert _minus().arities == frozenset({1, 2})


def test_a_declared_signature_takes_converted_arguments_and_gives_null_for_null() -> None:
    # `int?` and `float`: the int is converted, and the result may be null.
    minus = _minus()
    signature = minus.signature_for(
        (NqlType(INT, optional=True), NqlType(FLOAT, optional=False)), TYPE_CATALOG
    )
    assert signature == ScalarSignature(
        declared_by=minus,
        parameters=(NqlType(FLOAT, optional=True), NqlType(FLOAT, optional=False)),
        result=NqlType(FLOAT, optional=True),
        apply=_add,
        parameter_names=("left", "right"),
    )


def test_no_declared_signature_gives_the_operator_s_message() -> None:
    float_type = NqlType(FLOAT, optional=False)
    assert _minus().signature_for((float_type,), TYPE_CATALOG) == (
        "unary '-' not supported for this type"
    )


def test_an_aggregate_declaring_an_element_type_twice_is_rejected() -> None:
    with pytest.raises(AssertionError, match="declared twice"):
        ScalarAggregateFunction(
            "sum",
            signatures=(
                Signature((INT,), INT, _fold, parameter_names=("operand",)),
                Signature((INT,), FLOAT, _fold, parameter_names=("operand",)),
            ),
            optional_result=False,
            takes_error_elements=False,
        )


def test_an_aggregate_s_signature_names_its_parameter_as_the_aggregate_does() -> None:
    with pytest.raises(AssertionError, match="signature names"):
        ScalarAggregateFunction(
            "sum",
            signatures=(Signature((INT,), INT, _fold, parameter_names=("element",)),),
            optional_result=False,
            takes_error_elements=False,
        )


def test_a_primitive_with_equality_and_no_order_has_equal_but_not_less_than() -> None:
    point = PrimitiveType("point")
    type_catalog = DefaultTypeCatalog(
        primitives=(point,),
        conversions=(),
        comparisons=(Comparison(point, lambda value: value, ordered=False),),
    )
    argument = NqlType(point, optional=False)
    equal = SCALAR_FUNCTIONS["="].signature_for((argument, argument), type_catalog)
    assert isinstance(equal, ScalarSignature)
    assert equal.apply((1, 2), (1, 2)) is True
    assert SCALAR_FUNCTIONS["<"].signature_for((argument, argument), type_catalog) == (
        "operator '<' not supported for these types"
    )


def test_a_struct_field_with_equality_and_no_order_has_equal_but_not_less_than() -> None:
    point = PrimitiveType("point")
    type_catalog = DefaultTypeCatalog(
        primitives=(INT, point),
        conversions=(),
        comparisons=(
            Comparison(INT, lambda value: value, ordered=True),
            Comparison(point, lambda value: value, ordered=False),
        ),
    )
    struct = NqlType(
        StructType(
            fields=(
                FieldDef("p", NqlType(point, optional=False)),
                FieldDef("n", NqlType(INT, optional=True)),
            )
        ),
        optional=False,
    )
    equal = SCALAR_FUNCTIONS["="].signature_for((struct, struct), type_catalog)
    assert isinstance(equal, ScalarSignature)
    assert equal.result == NqlType(BOOL, optional=True)
    assert equal.apply({"p": (1, 2), "n": None}, {"p": (1, 3), "n": 1}) is False
    assert SCALAR_FUNCTIONS["<"].signature_for((struct, struct), type_catalog) == (
        "operator '<' not supported for these types: field 'p' is a 'point', which has no order"
    )
